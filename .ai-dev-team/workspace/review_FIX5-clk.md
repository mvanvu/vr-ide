# Verify CLK (qc, single verifier) - worktree .worktrees/clk, team/clk on c039c268, uncommitted

Verdict: QC_PASS CLK (0 blocker, 0 major, 2 minor).

## Files read
| File | How |
|---|---|
| crates/vr-ide/src/clock.rs (new) | read whole |
| crates/vr-ide/src/lunar.rs (new) | read whole |
| crates/vr-ide/src/app.rs | diff read |
| crates/vr-ide/src/app_tests.rs | diff read |
| crates/vr-ide/src/empty_workspace_tests.rs | diff read |
| crates/vr-ide/src/event_loop.rs | diff and step/run code read |
| crates/vr-ide/src/i18n/en.toml | diff read |
| crates/vr-ide/src/i18n/vi.toml | diff read |
| crates/vr-ide/src/lib.rs | diff read |
| crates/vr-ide/src/remote_file_tests.rs | diff read |
| crates/vr-ide/src/session_tests.rs | diff read |
| crates/vr-ide/src/time.rs | read whole |
| crates/vr-ide/src/ui/tabs.rs | diff read |
| crates/vr-ide/src/workspace_tests.rs | diff read |
| 44 `.snap` files (list in 04_dev_CLK.md `## Files`) | skipped - checked by script (snaps.py) |

## Findings
1. [minor] crates/vr-ide/src/clock.rs:66-76 (`offset`) - a `TZ` that is not a zoneinfo name is ignored.
   Scenario: `TZ=XYZ-3` (POSIX rule; also `UTC0`, `<+07>-7`): the release binary showed 10:40 (system zone +07), while `date` under the same `TZ` uses UTC+3, 4 hours behind what was shown. `Zone::current` returns unknown and the code falls back to `/etc/localtime`.
   Expected: the time of the `TZ` in force, or keep the fallback as a decision noted in the task notes. Rare setup; named zones work (Asia/Kolkata verified).
2. [minor] crates/vr-ide/src/workspace.rs:510 (file not in the diff) - doc of `Workspace::label` still says "What the window is called", which is no longer true.
   Expected: describe it as the workspace's short name (status bar, notices).

Notes (not findings):
- Two month starts in 1968-2100 depend on a new moon within about 1 minute of local midnight: the code gives 2072-12-09 = 30/10 and 2077-11-15 = 30/9, the independent computation gives 1/11 and 1/10 (the following 29 days differ by one day). This is below the accuracy of either method (delta-T is a forecast); the code follows the published Ho Ngoc Duc series.
- A consequence of AC-11: several vr-ide windows now have the same title.
- A zone change while running shows at the next minute (decision D? in the notes; code reading only, `/etc/localtime` was not changed on this machine).

## Rule check T CLK
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 14 source files: clock, lunar, title, tick, tab row, i18n, tests; snapshots change row 1 only |
| BASE-2 | pass | row and title match AC-11 and D-FIX5-22 in vi and en (tests, release TUI, X11 window) |
| BASE-3 | pass | developer red.log 0 passed / 11 failed, mutation.log for the loop test |
| BASE-6 | pass | `rule-checks.sh comments CLK`: added lines all `other`, English, no history or line narration |
| BASE-9 | pass | title and row hold only i18n strings and digits (`app.rs` `title`, `clock.rs` `line`); no folder or server text reaches the title sequence |
| BASE-16 | pass | reuses `now_secs`, `utc_offset`, `load_zone`; no new dependency; lunar conversion is the removed `astro.rs` solar-to-lunar part only |
| BASE-20 | pass | removed title text: `Workspace::label` still used elsewhere; all `clock.*` keys used; no user doc describes the title or the row (grep README.md, docs/); tests/window scripts find the window by pid |
| BASE-23 | pass | terminal (`--tui`, with and without a tab, 30 and 100 columns) and X11 window both run from the release binary |
| BASE-32 | pass | D-FIX5-22: both places show the clock, lunar part dim, only solar-to-lunar returns |
| BASE-51 | pass | developer: mutation restored with cp + cmp; qc ran in a copy, worktree not edited |
| COST-26 | pass | developer ran the related set (snap.log 412 passed) after lib.log; qc: lib 2343 passed |
| AC-11 | pass | see evidence |
| USER-13 | pass | date, lunar date and narrowing computed in code |
| USER-21 | pass | new files hold dates and public calendar sources only |
| USER-22 | pass | removed tests `title_shows_project_root`, `the_window_title_follows_a_workspace_switch`: 0 hits; control-character filter removed with the folder text it guarded |
| USER-25 | n-a | no user doc changed |

## Evidence (artifacts in qa-artifacts/CLK-qc/)
1. Lunar (indep.py, cmp.py; own Meeus ch.49 new moons + ch.25 sun, not the Ho Ngoc Duc series): 48578 days 1968-2100 compared, 60 mismatches, all from the two near-midnight new moons above. 1645 month starts, 49 leap months, Tet equal in all 133 years. Vietnam/China calendars differ in 60 years (Tet: 1968, 1969, 1985, 2007, 2030, 2053) and the code follows the Vietnamese one.
2. Tests: `cargo test -p vr-ide --lib -- clock lunar event_loop tabs time` 85 passed (test.log); whole lib 2343 passed, 0 failed, 11 ignored, no `.snap.new` (lib.log); remote_guard 36 passed 1 ignored, ssh_sources 15 passed (integ.log). Minute, midnight, new year and clock set back are covered by `clock::tests`.
3. Release build (release.log) shows the real time, not the test clock: TZ=Asia/Kolkata showed 09:10 at 03:40 UTC (probe.log). crates/vr-ide/tests asserts nothing on the date.
4. Redraw and title (probe.py, probe.log, two minute boundaries, no input): one title write per minute at hh:mm:00.0; with a file open (row hidden) the only output in the boundary window is the 57-byte title sequence; on the empty window the row changes one cell (welcome monitor redraws are separate).
5. Zone read (strace-localtime.log): one open + readlink of `/etc/localtime` at start and at each minute, on the UI thread; a local regular file, `load_zone` refuses non-files and caps the read at 256 KiB.
6. X11 window under private Xvfb (gui.py, gui-top.png): row "Wednesday, 23/12/2026  09:14  lunar 15/11", title changed 09:13 -> 09:14 while idle.
7. Snapshots (snaps.py): 44 modified, each differs in the first screen row only (plus dropped `assertion_line` headers).
8. Narrow: 30 columns drops the lunar part (release TUI and `clock_first_row_at_three_widths` in vi and en); narrower steps `clock_line_drops_whole_parts_when_narrow`.

## Not run
Wayland window (X11 only), a live zone change and a live clock step on the machine, clippy (developer: `-p vr-ide` ok; batch gate).

QC_PASS CLK
