# P5-W welcome UI findings (worktree .claude/worktrees/p5w)
- Files: crates/vr-ide/src/ui/welcome.rs, welcome_calendar.rs, tests/welcome_tests.rs (no shared theme file touched).
- Check: `cargo check --workspace --all-targets` via run-heavy.sh: Finished, no errors. No cargo test run (USER-20).

## Per finding
- U-2: `place` returns (r, 0, end) whenever w == 0 (no rule/blank row reserved for an undrawn block). Test `multi_root_with_other_workspaces_keeps_the_card_on_the_left_at_120x40`; `calendar_snapshots_multi_root_narrow_form` renamed `calendar_snapshots_multi_root_page_form`.
- U-6: `aligned_cols` sets one pair_x for the page's paired rows (widest left value + 2, never below 29). Test `a_thanh_long_day_keeps_the_second_labels_in_one_column` (new snapshot welcome_cal_thanh_long_vi_120x40).
- U-7: Palette gets `orange` and `hour_span`; dark ANSI themes (dim DarkGray): pink Red -> Indexed(205), orange Yellow -> Indexed(208), hour range Indexed(248); light (dim Gray): hour range Indexed(240). Contrast: today text Black on 205 (#ff5faf) 7.5:1; orange 208 on default dark bg > 9:1; 248 on 236 5.5:1; 240 on 254 5.6:1. Synthwave unchanged. Meters keep `warn`.
- U-8: `sep` uses welcome_dim (Indexed(243), 4.54:1 on white) when the theme gutter is Gray.
- U-9: compact() draws " Disk Cleanup " under DSK (local place, meters supported, free rows > hint count so no hint is lost) and pushes WelcomeHit::DiskCleanup. 40x12 unchanged (no button). Test `compact_welcome_has_the_disk_cleanup_button_when_rows_allow` (new snapshot welcome_compact_disk_cleanup_50x24).

## Expected snapshot changes (gate regenerates)
- welcome_cal_multi_root_{en,vi}_120x40 (and _120x36 if the page now fits), welcome_cal_five_workspaces_{en,vi}_120x40 (if place change affects), welcome_cal_nov2026_* (facts column, Thanh Long), dark-theme w1 style snapshots (pink/orange/hour range), welcome_w1_styles_light_vi_80x24 (separator colour), light hour-range styles; new: welcome_cal_thanh_long_vi_120x40, welcome_compact_disk_cleanup_50x24.

## Rule compliance
BASE-11/24 pass (no git write); COST-8 pass (Edit/Write only; one rejected python heredoc, no effect); USER-20 pass (one queued cargo check); D177/D183/D186 pass by design (card on left, no restyle); COMPACT pass; contrast >= 4.5:1 per numbers above.
Note: one stray edit in the main tree (welcome.rs) was reverted at once; main tree crates diff is empty.

## U-10 (from P5-M)
- welcome_accounts.rs window(): usage::reset_clock -> usage::reset_clock_lang(t, now, zone, lang). Compiles only after P5-M (team/p5m) merges; not re-checked here (the single cargo check ran before this line). Vi welcome-accounts snapshots with a weekly reset date change to "→2/12 15:10" (welcome_accounts* vi snapshots, and welcome snapshots that show the accounts block in vi).
