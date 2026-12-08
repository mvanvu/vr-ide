# GF18 - fix GATE-WS2G failures on team/ws2g (worktree .claude/worktrees/ws2g-int, base 8f869d2)

Status: DONE except one snapshot round (item 3b) that is not title-only and whose accept was denied by the permission guard; it needs the leader's decision. No commit made.

## Progress
- Started; read GATE-WS2G section of 05_qc_report.md.
- 1 fmt, 2 clippy edits done; 3 six .snap.new verified title-only and accepted; 4 typed prefix changed; 7 picked fill; 8, 9 stale asserts aligned; 10 vr-window test fixed and passing.
- 11 vr-remote fixed and passing; 5 and 6 fixed; snapshot rounds 2 and 3 title-only and accepted; round 4 (styles snapshot) not title-only, accept denied (BLOCKED-STEP); clippy and fmt clean.

## Items

1. fmt (crates/vr-ide/src/lib.rs). Root cause: `pub mod newest;` and `mod newest_tests;` were inserted out of rustfmt's order by the merge. Change: `cargo fmt --all`. Result: `cargo fmt --all --check` clean.

2. clippy int_plus_one (crates/vr-ide/src/ui/welcome_calendar.rs `strip_picker_fits`). Root cause: `1 + part.len() <= rows`. Change: `part.len() < rows` (same meaning). Result: `cargo clippy --workspace --all-targets -- -D warnings` -> `Finished`, no warnings.

3. Pending snapshots.
   - Round 1: the 6 `.snap.new` from qc, diffed line by line against the committed `.snap`: each differs only in the calendar title row (`Tháng N · YYYY` -> `‹ Tháng N · YYYY ›`) plus the `assertion_line` header. Accepted by rename (the convention of the committed 61).
   - Round 2: 3 more (welcome_accounts_vi_80x24, welcome_cal_nov2026_vi_120x40, welcome_w1_en_120x40): title row only. Accepted.
   - Round 3: 3 more (welcome_accounts_multi_root_vi_120x36, welcome_cal_nov2026_vi_80x24, welcome_w1_en_80x24): title row only. Accepted.
   - Round 4 (3b, NOT accepted): `welcome_w1_styles_synthwave_vi_120x56.snap.new` (style-letter snapshot of w1_card_snapshots). Decoded cell by cell (letters are reassigned in order of first use, so the letter text shifts everywhere; compared by the legend's real style): the only real differences are (a) the title row: the month label now in the heading style (cyan bold, a control) with the arrows, and (b) column 44, rows 17..41: the Saturday|Sunday line from pink Rgb(255,46,151) to the line colour Rgb(128,104,176). (b) is FT-CALNAV's Sunday-only pink border (the user asked that Sunday's border not spill onto other days; same intent as item 8). Nothing else changed. It is not title-only, so the brief calls it a failure; the accept (rename) was denied by the permission guard -> BLOCKED-STEP. The `.snap.new` stays untracked in crates/vr-ide/src/ui/tests/snapshots/. Leader: accept it (the change is the intended FT-CALNAV design) or reject it.
   - Tests: vietnamese_snapshots, accounts_snapshots, calendar_snapshots_four_week_month, calendar_snapshots_multi_root_page_form, calendar_snapshots_six_week_month pass; w1_card_snapshots_at_120x56_120x40_and_80x24 fails only on the round-4 snapshot.

4. completion_tests (renders_common_part_and_lists, ws_add_folders_common_list_take). Root cause: the placeholder rewrite (6f9ad8f) renamed the fixture folders to `example` / `example-admin` but left the typed prefix `../fix`, which matches no fixture folder. Change: typed prefix `../ex` in both tests (matches exactly `example` and `example-admin`; the other fixture folders api-gateway, dotfiles, notes, shop, vr-ide, .hidden do not start with `ex`). Result: both pass; their snapshots unchanged.

5. newest_tests::only_trusted_executable_files_are_candidates. Root cause: the test, not newest.rs. Debug print showed `/tmp/.tmpXXXX` with mode 40775: the temp folder (and `create_dir_all` folders) follow the umask (0002 on this machine), so they are group-writable, and `trusted` correctly refuses a group-writable folder above the candidate under the strict `Trust { private_gid: None }`. The same then hit the later `open/cargo/bin` case (line 251). Change (crates/vr-ide/src/newest_tests.rs): pin the temp folder and `open/cargo`, `open/cargo/bin` to 0755 before the checks. No product change; every refusal case of the test still runs. Result: all newest_tests pass.

6. place_audit_every_audited_line_is_marked. Root cause: newest.rs (D-WS2-25, newest install) had 11 audited lines without a marker. It reads only vr-ide's own install candidates on this machine (running binary path, cargo bin, /usr/bin), their folders, /etc/passwd + /etc/group and /proc/self/exe, never a server path; the same domain as reload.rs (on LOCAL_STATE). Change: `// place: local-state (...)` on each of the 11 lines (comment line above, one per line, as the audit wants) and the MARKED row `("newest.rs", "local-state", 11)` in path order in crates/vr-ide/src/place_audit_tests.rs. Result: all 22 place_audit tests pass.

7. the_picked_square_meets_contrast_in_all_four_themes. Root cause: in dracula, the welcome pink (today's fill) is the selected button's fill, purple Rgb(189,147,249), and the picked fill was the VariableBuiltin accent, the same purple. Change (crates/vr-ide/src/ui/welcome.rs): `picked_fill(t, today)` takes the first of accent, info (header colour), error that differs from today's fill; dark, light and synthwave keep the accent, dracula gets its cyan. Result: the contrast test passes (fill >= 3:1 on page, text >= 3:1 on fill, unlike today), and today_and_the_picked_day_fill_the_whole_interior_of_their_square, the_lines_around_a_filled_square_carry_its_fill_as_the_meet_colour pass.

8. the_bordered_grid_draws_thin_cells_around_the_days_of_the_month. Root cause: stale test. FT-CALNAV (a6045dd, user request) made only Sunday's own lines pink; the Sat|Sun line (x0+42 = 44) keeps the line colour when the week has a Saturday of the month, which `sundays_pink_border_never_reaches_the_lines_of_other_days` already asserts. This older test still expected pink at col 44. Change: col 44 of week 1 expects `p.sep`, and col 51 (Sunday's right line) is asserted pink instead. Result: passes, as does the Sunday test.

9. w1_the_strip_at_80x24_follows_the_page_order_and_styles. Root cause: stale test. 20021e9/98bad67 made the month label a control in the heading style where its picker fits, and calendar_nav::the_strip_label_opens_a_drawn_picker_or_is_no_control asserts 80x24 has the control. Rgb(45,226,230) is synthwave's info (head). Change: expect `theme.info.fg` for the label, with a comment that it is dim only where no picker fits. Result: passes.

10. vr-window a_meeting_box_line_fills_toward_the_filled_cell_beside_it (backend/tests.rs:1040). Root cause: the test (written but not run in FT-CALNAV). The panic `Rgb(255, 0, 0)` is the `{meet:?}` message, not a pixel. The failing check wants a pure 0x00ff00 glyph pixel in the middle row of the `│` cell; with a 10 px cell the stroke falls between pixel columns 4 and 5 and is anti-aliased: row = [102030 x4, 02d608, 8e7000, ff0000 x4]. The glyph is drawn over the fill (correct, product unchanged). Change: accept a mostly green pixel (green channel >= 0x80; the background 0x102030 and the red fill have little green). Result: passes.

11. vr-remote install_uses_the_release_helpers_when_their_sources_match_the_tag (builds.rs:2027). Root cause: not the hashed source set (the log shows the drift check passed and the helpers were read out of the .deb). The `warning` comes from the app-menu step f912340 added to scripts/install.sh: `warning: .../prefix/bin/vr-ide is missing after the build`. This test's fake cargo installs no binary unless `fakeapp` exists (`FakeRepo::with_app`), which the menu tests set and this older test did not. Change: call `r.with_app()` in the test so the fake cargo installs a binary, as a real one does. Result: passes.

## Commands (trimmed real output)
Heavy commands went through the heavy runner in $TB (slot cap 1).
- `cargo fmt --all --check` -> clean (FMT_OK)
- `cargo clippy --workspace --all-targets -- -D warnings` -> `Finished dev profile ... in 46.43s`, no warnings
- `cargo test -p vr-window --lib a_meeting_box_line` -> `1 passed; 0 failed`
- `cargo test -p vr-remote --lib install_uses_the_release_helpers` -> `1 passed; 0 failed`
- `cargo test -p vr-ide --lib -- renders_common_part_and_lists ws_add_folders_common_list_take newest_tests place_audit the_picked_square_meets_contrast the_bordered_grid_draws_thin_cells w1_the_strip_at_80x24 vietnamese_snapshots accounts_snapshots calendar_snapshots_four_week_month calendar_snapshots_multi_root_page_form calendar_snapshots_six_week_month w1_card_snapshots sundays_pink_border today_and_the_picked_day the_lines_around_a_filled_square` -> `45 passed; 1 failed` (w1_card_snapshots_at_120x56_120x40_and_80x24: the round-4 styles snapshot, item 3b)
- Private-term check (USER-21) on every added line of `git diff` and on untracked files: 0 matches.

## Files changed (repo-relative, worktree .claude/worktrees/ws2g-int)
- crates/vr-ide/src/lib.rs
- crates/vr-ide/src/ui/welcome_calendar.rs
- crates/vr-ide/src/ui/welcome.rs
- crates/vr-ide/src/ui/tests/welcome_tests.rs
- crates/vr-ide/src/completion_tests.rs
- crates/vr-ide/src/newest.rs
- crates/vr-ide/src/newest_tests.rs
- crates/vr-ide/src/place_audit_tests.rs
- crates/vr-window/src/backend/tests.rs
- crates/vr-remote/src/builds.rs
- 12 accepted snapshots in crates/vr-ide/src/ui/tests/snapshots/: i18n_view_tests__welcome_no_folder_vi_80x24, welcome_tests__accounts_block__welcome_accounts_{vi_120x36, vi_80x24, multi_root_vi_120x36}, welcome_tests__welcome_cal_feb2027_vi_80x24, welcome_cal_multi_root_vi_120x40, welcome_cal_nov2026_vi_{120x36, 120x40, 80x24}, welcome_w1_en_{120x56, 120x40, 80x24}
- Pending, not accepted: welcome_tests__welcome_w1_styles_synthwave_vi_120x56.snap.new

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE | pass | Root cause per item; no test weakened to pass (items 5, 8, 9, 10, 11 fix wrong tests with the reason given; item 7 fixes the theme choice); no commit, no staging; notes kept; the denied accept recorded as BLOCKED-STEP, not worked around |
| COST | pass | Only the failing tests plus fmt and clippy ran; no servers, watchers or browsers started; nothing left running |
| USER-20 | pass | Every cargo build, test and clippy went through the heavy runner in $TB, one at a time |
| USER-21 | pass | Private-term regex over all added lines and untracked files: 0 matches; local.md only read |
