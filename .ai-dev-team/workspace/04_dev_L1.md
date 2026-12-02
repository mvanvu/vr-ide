# L1 welcome calendar declutter
- Files changed: crates/vr-ide/src/ui/welcome_calendar.rs; crates/vr-ide/src/ui/tests/welcome_tests.rs (two tests of the block adjusted: no inner divider, page is 7 rows); 27 snapshots of screens with the calendar behind them (welcome_cal_*, welcome_*_120x40, ai_view 120x40, slash, terminal_right). ui/welcome.rs untouched.
- Spec: 02_ui-spec.md "C3 delta: welcome calendar block, L1 declutter" (problems, chosen layout, kept/changed decisions).
- Renders: qa-artifacts/L1/before/*.ans and after/*.ans (cat them; en/vi, dark/light, nov2026 120x36/120x40/80x24/40x12, feb2027 120x36/80x24, multiroot 120x36). Throwaway dumper: qa-artifacts/L1/dumper.rs.txt (appended to welcome_tests.rs, restored, cmp same). welcome_calendar.rs.before is the pre-change copy.
- Commands: `cargo test -p vr-ide welcome` 64 passed; whole crate via run-heavy with INSTA_UPDATE=always once: 1496 passed, 1 failed `remote_file_tests::remote_file_untitled_save_as_leaves_other_files_versions_alone` (not mine, passes alone: 1 passed). Guard (fmt --check && clippy -D warnings) output in qa-artifacts/L1/guard.txt, exit 0.
- Leader note for welcome.rs: none needed (page_reserve stays 12 rows in every month; 4-5 week months now fill the 7-row page).
- Out of scope: strip form (80x24) keeps its `·` joined rows; no 40x12 change (no calendar block there).
- Nothing left running.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (all) | pass | scope kept to the block + its tests/snapshots; notes from the start; no commits; guard exit 0 |
| BASE-51 | pass | temp dumper in welcome_tests.rs restored, cmp equal |
| COST | pass | one whole-crate run, snapshots regenerated once after code final; no polling |
| REAL | pass | before/after from the real render with real almanac data (28/11/2026, 10/2/2027) |
| COMPACT | pass (intent) | terminal: no dead row in 4-5 week months, worst-case strings (Thứ Năm, long spirit) fit 52 cols |
| USER-2 | pass | .ans files printable with cat |
| USER-3 | pass | single chosen layout, no option round |

## Guard
Command (run through run-heavy.sh, in the l1 worktree):
`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
Exit code: 0. Last lines of qa-artifacts/L1/guard.txt:
```
    Checking arboard v3.7.0
    Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/l1/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2m 23s
exit 0
```

## Not mine
not mine: remote_file_tests::remote_file_untitled_save_as_leaves_other_files_versions_alone — panicked at crates/vr-ide/src/remote_file_tests.rs:1129:50 in the whole-crate run; rerun alone: `cargo test -p vr-ide remote_file_untitled_save_as` 1 passed (flaky under load, file untouched by L1).

## Quick pass (D96 minor 2, minor 4) on top of 056727a
- welcome_calendar.rs: `PAGE_ROWS` is 6 again; a six-week month (block > 6) keeps the 7-row page with the spirit line (`Shape::Page`), four and five-week months use `Shape::PageShort`: the spirit is back on the Tiết row (`Tiết X · spirit · Xung`, split in two rows when it does not fit), so RECENT keeps what it showed before L1. Trade-off: the `·` chain returns on that row in 4-5 week months (D96).
- Tests (welcome_tests.rs): `a_five_week_month_keeps_the_six_row_page_and_the_recent_files` (red on 056727a: proven by restoring that welcome_calendar.rs and running it, FAILED; green now; checks Tiết at rule+7 with the spirit, `RECENT · +2 more` at 120x40 multi-root, and the six-week page keeping the spirit above Tiết); `gio_tot_nen_and_kieng_start_their_values_at_one_column` (page at 120x36, strip at 80x24 and 80x40, no snapshots); the four-week test back to the 6-row page.
- Snapshots regenerated once: welcome_120x40, welcome_cal_feb2027_{en,vi}_120x36, welcome_legacy_keyboard_120x40, welcome_multi_root_120x40, welcome_no_folder_120x40, slash_list_120x40 (render_slash_mode), ai_hidden_notify_120x40, i18n welcome_vi_120x40.
- `cargo test -p vr-ide welcome`: 66 passed; the three other tests that showed the calendar (render_slash_mode, ai_hidden_notify, vietnamese_snapshots) pass after their snapshot update. Whole crate before that update: 1496 passed, 3 failed (those three snapshots).
- After renders for the 5-week case: qa-artifacts/L1/after/jan2025_{120x36,120x40,80x24,multiroot_120x40}.{en,vi}.{dark,light}.ans.
- Temp dumper restored, cmp same.

### Guard (re-run after the code was final)
Command: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (via run-heavy.sh)
Exit code: 0. Last lines of qa-artifacts/L1/guard.txt:
```
    Checking vr-ide v0.1.0 (/home/rainy/DEV/vr-ide/.claude/worktrees/l1/crates/vr-ide)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 10.33s
exit 0
```
