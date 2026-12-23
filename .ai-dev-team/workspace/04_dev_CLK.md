# CLK clock in the first row and the window title

## Result
The first row without tabs and the window title show weekday, solar date, time and lunar day/month. No folder list in either.

First row (test `clock_first_row_at_three_widths`, trailing blanks cut):
```
vi 120 | Thứ Tư, 23/12/2026  10:12  15/11 ÂL
vi  60 | Thứ Tư, 23/12/2026  10:12  15/11 ÂL
vi  30 | Thứ Tư, 23/12/2026  10:12
en 120 | Wednesday, 23/12/2026  10:12  lunar 15/11
en  60 | Wednesday, 23/12/2026  10:12  lunar 15/11
en  30 | Wednesday, 23/12/2026  10:12
```
(each row starts with one space)
Title: `vr-ide — Wednesday, 23/12/2026  10:12  lunar 15/11` (vi: `vr-ide — Thứ Tư, 23/12/2026  10:12  15/11 ÂL`).

Known pairs (rows of the removed lunar tests, now in `lunar.rs`):
- 2027-02-06 = 1/1 (Tết), Vietnamese Wikipedia Tết table.
- 2025-07-25 = 1/6 leap, Hong Kong Observatory 2025 table.
- 1985-01-21 = 1/1 (China: 20 February), Wikipedia "Vietnamese calendar".

## Decisions taken without the user
- D? (CLK): narrower than the listed drops (lunar, weekday, year), the row shows the time alone, then nothing.
- D? (CLK): a time-zone change is read at the next minute change (the zone is read once a minute); a clock change and resume show at the next loop pass.
- D? (CLK): leap month reads `1/6 nhuận ÂL` / `lunar 1/6 leap`.
- D? (CLK): the loop already wakes every 50 ms, so `next_wake` is unchanged and the clock adds no wake-up; each pass reads the time only.
- D? (CLK): the lunar year was not brought back (nothing shows it).
- D? (CLK): the date and time use the normal text colour, the lunar part the dim one.

## For the leader
- WEL hides this row through `layout.tabs.height == 0`; the tick already respects that. WEL and CLK change the same snapshots: regenerate the snapshots once after merging both.
- `remote_guard` (merge check) and the full workspace suite were not run here (batch gate).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| local time and zone | `time.rs`, `b26e05d0^` | reused `now_secs`, `utc_offset`, the zone loader (new `Zone::current`); no new dependency |
| lunar conversion | `b26e05d0^:crates/vr-almanac` | solar to lunar only, in `lunar.rs` |
| cell width | `ui/tabs.rs` | `Span::width`, as there |

## Failure cases
- today's date or the machine zone in a test: test `clock.rs` suite (clock fixed at 2026-12-23 10:12, zone UTC under test)
- redraw loop: test `clock.rs::clock_changes_once_a_minute_and_follows_a_step_back`, `clock_tick_redraws_only_while_the_row_shows`, `event_loop.rs::a_new_minute_writes_the_title_without_a_redraw`
- wrong lunar date at midnight, new month, Tết, leap month: test `clock.rs::clock_minute_turns_over_at_midnight_and_new_year`, `lunar.rs::lunar_dates_match_published_rows`, `lunar_tet_is_1_1_and_the_eve_is_in_month_12`
- narrow row cuts a number: test `clock.rs::clock_line_drops_whole_parts_when_narrow`

## Commands
- red (stubs): `cargo test -p vr-ide --lib -- clock lunar` -> 0 passed; 11 failed (`qa-artifacts/CLK/red.log`)
- `cargo check --workspace --all-targets` -> ok, 0 warnings (`check.log`)
- `cargo test -p vr-ide --lib` -> 2324 passed; 20 failed, all first row or old title assertions (`lib.log`)
- same, filtered to those and the related modules, after the fixes -> 412 passed; 0 failed; 3 ignored (`snap.log`)
- mutation (title only written on a redraw) -> `a_new_minute_writes_the_title_without_a_redraw` FAILED; restored with cp + cmp; then 23 passed with `place_audit`
- `cargo clippy -p vr-ide --all-targets -- -D warnings` -> ok (`clippy.log`)
- guard: `cargo fmt --all --check` -> ok; `cargo clippy --workspace --all-targets -- -D warnings` -> not run whole (batch gate), `-p vr-ide` ran

## Self-review
- Diff read: title, tick and loop paths; snapshot diffs are the first row only (plus two dropped `assertion_line` headers).
- Removed tests: `title_shows_project_root`, `the_window_title_follows_a_workspace_switch` (replaced by clock tests); title asserts in `empty_workspace_tests`, `session_tests` dropped, in `workspace_tests` now assert `workspace.label()`.
- `Workspace::label` stays: used by the status bar and the "already open" notices.
- No user doc describes the title or this row (grep of README.md and docs/): none changed.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: clock, lunar, title, tick, tabs branch, i18n, tests and first-row snapshots |
| BASE-2 | pass | `clock.rs` tests match the AC-11 formats in both languages |
| BASE-3 | pass | `qa-artifacts/CLK/red.log` 11 failed; mutation run for the loop test |
| BASE-4 | pass | `## Commands` and the logs in `qa-artifacts/CLK/` |
| BASE-9 | pass | the title no longer holds folder names, so no untrusted text reaches the title sequence (`app.rs` `title`) |
| AC-11 | pass | `clock_first_row_at_three_widths`, `clock_title_has_the_line_and_no_folder` |
| USER-3 "no UI spec, no mockup; the layout is given in your row and brief" | pass | none written; layout follows AC-11 |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | date, lunar date and narrowing are computed in `clock.rs` / `lunar.rs` |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | new files hold only dates and public calendar sources |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | `grep -rn 'title_shows_project_root\|follows_a_workspace_switch' crates docs README.md` -> 0 hits |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | no user doc changed: grep for title / first row in README.md and docs/ -> 0 hits |

## Files
crates/vr-ide/src/app.rs
crates/vr-ide/src/app_tests.rs
crates/vr-ide/src/empty_workspace_tests.rs
crates/vr-ide/src/event_loop.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-ide/src/lib.rs
crates/vr-ide/src/remote_file_tests.rs
crates/vr-ide/src/session_tests.rs
crates/vr-ide/src/snapshots/vr_ide__divider_tests__divider_hover_bottom_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__divider_tests__divider_hover_bottom_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__divider_tests__divider_hover_right_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__divider_tests__divider_hover_right_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__remote_file_tests__remote_file_link_prompt_vi_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_error_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_error_40x12.snap
crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_error_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_40x12.snap
crates/vr-ide/src/snapshots/vr_ide__slash_tests__render_slash_list_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__terminal_tab_bar_normal_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__terminal_tab_bar_normal_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_right_tests__render_terminal_panel_right_editor_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_exited_terminal_40x12.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_exited_terminal_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_palette_terminal_commands_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_long_titles_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_120x40.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_40x12.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_80x24.snap
crates/vr-ide/src/time.rs
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_40x12.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_empty_project_40x12.snap
crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__render_empty_project_80x24.snap
crates/vr-ide/src/ui/tabs.rs
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_no_folder_vi_40x12.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_no_folder_vi_80x24.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_40x12.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__i18n_view_tests__welcome_vi_80x24.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_200x60.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_80x24.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_40x12.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_80x24.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_vi_40x12.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_hosts_vi_80x24.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_legacy_keyboard_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_120x40.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_200x60.snap
crates/vr-ide/src/ui/tests/snapshots/vr_ide__ui__tests__welcome_tests__welcome_no_folder_80x24.snap
crates/vr-ide/src/workspace_tests.rs
crates/vr-ide/src/clock.rs
crates/vr-ide/src/lunar.rs

DONE CLK
