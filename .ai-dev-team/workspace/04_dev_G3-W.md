# G3-W GATE3 fix round (welcome)
Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/g3w. Files: crates/vr-ide/src/ui/welcome_accounts.rs (fmt only), crates/vr-ide/src/ui/tests/welcome_tests.rs, 43 snapshot files under crates/vr-ide/src/ui/tests/snapshots/ and crates/vr-ide/src/snapshots (terminal_right).

## Items
1. fmt: rustfmt on welcome_accounts.rs (line 199 wrapped); `rustfmt --check` of both files prints nothing.
2. a_thanh_long_day_keeps_the_second_labels_in_one_column: the Tai than label sits on the "Hy than" row, an EXTRA unit the 40-row page drops (the collected snapshot ends at the Xung tuoi row). The new snapshot stays at 120x40 (accepted as drawn); the column assertions now read a 120x60 draw, where the extra row shows. Search window (first 58 columns) is right and unchanged. Not run (USER-20): the 120x60 height is derived from the unit list in welcome_calendar.rs, not executed.
3. the_today_chip_and_the_light_dim_follow_the_theme: expected pink comes from `w1_pink`, now mapped as production does (Red + dim DarkGray -> Indexed(205), U-7). Light and synthwave checks untouched.
4. the_page_shows_whenever_the_shortest_lists_fit: 39 -> 37. Reason: welcome.rs left_column `place` returns early when w == 0 ("a block that is never drawn reserves no rule and no blank row"), i.e. 2 rows fewer reserved (U-2).
5. w1_every_element_wears_the_style_of_the_image_in_every_theme: same `w1_pink` fix (Indexed(205) for the dark numeral, CN, today block; also used at :2243 and :2309).
6. Snapshots: all accepted by copy, `assertion_line:` header dropped. None rejected.

## Snapshot table (41 .snap.new = 43 files incl. nothing else; every line explained)
| Group | Files | Change | Reason |
|---|---|---|---|
| ai_view 80x24 (13), terminal_right 80x24 (2) | ai_panel, ai_panel_six, ai_exited, ai_usage, ai_empty, ai_account_busy, ai_account_remove, ai_picker_folder_step(+_none), ai_scroll_bar(+_back), ai_tab_menu(+_remove), terminal_right(+_editor) | left column gets "Disk Cleanup" row at row 8, rows below move down one; right of col 49 byte-identical (verified by diff) | U-9 + D224 |
| orch 80x24 (agent x4, board x2, monitor list x2, gate_detail, safety x2) | orch_* 80x24 | same Disk Cleanup row; monitor safety/gate detail also wrap the "Change (rendered by vr-ide ...)" label and the `-- never push ... ◀ safety` line | U-9/D224 + P5-M wrap |
| orch monitor safety_detail 120x40 (dark, light) | 2 | right pane safety line/labels wrap one more row, later rows shift | P5-M |
| welcome_cal_multi_root en/vi 120x40 | 2 | card stays left, calendar page in the left column (no CALENDAR strip right), RECENT/WORKSPACES not drawn there | U-2 |
| welcome_cal_nov2026 en/vi 120x40 | 2 | Tiet row: second label column moves from 31 to 34 | U-6 |
| welcome_cal_thanh_long_vi_120x40, welcome_compact_disk_cleanup_50x24 | 2 new | new tests' snapshots | U-6, U-9 |
| welcome_w1_styles dark vi 80x24/120x40/120x56 | 3 | Red -> Indexed(205); Yellow -> Indexed(208); hour range DarkGray -> Indexed(248) (120x56) | U-7 |
| welcome_w1_styles light vi 120x56 | 1 | hour range Indexed(243) -> Indexed(240) | U-7 |
| welcome_w1_styles light vi 80x24 | 1 | separator style Gray merges with dim Indexed(243); legend letters renumbered | U-8 |
| welcome_accounts vi / multi_root vi 120x36 | 2 | `→Dec 2 15:10` -> `→2/12 15:10` | U-10 |

## Check
`cargo check --workspace --all-targets` via run-heavy.sh: Finished `dev` profile in 36.80s, no errors. No cargo test (USER-20); tests 2-5 and the snapshots are unrun here.
Nothing left running.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage/commit/stash/checkout |
| BASE-24 | pass | no merge in task |
| COST-8 | pass | batched edits; perl -pi for the header strip |
| COST-15 | pass | rustfmt on the two changed files only; one check run |
| USER-20 | pass | one queued cargo check, no cargo test |

## GATE4 quick pass
Worktree /home/rainy/DEV/vr-ide/.claude/worktrees/g4w (7deb08c). File: crates/vr-ide/src/ui/tests/welcome_tests.rs only.
- w1_every_element_wears_the_style_of_the_image_in_every_theme: added `w1_orange` (warning colour; Yellow -> Indexed(208) when dim is DarkGray, mirroring welcome.rs Palette) and used it for the "spirit" and "star" checks (:2116-2117).
- Other U-7 tokens in that test: the good-hours range ("23-1") was still expected at dim; added `w1_hour_span` (dark 248, light 240, else dim) and used it for the "hours" check. Pink (numeral, CN, Kiêng, today) already goes through `w1_pink`; no other old values found.
- Check: rustfmt on the file; `cargo check --workspace --all-targets` via run-heavy.sh: Finished in 36.72s. No cargo test (USER-20), so the test is unrun. Nothing left running.
