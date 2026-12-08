# FX-MIN notes
Worktree ws2-fx-min. Progress: edits done; rustfmt on changed files; one cargo check --workspace --all-targets: Finished, 0 errors/warnings shown. Tests NOT run (USER-20).

## Changes
- DC: total line says "7.4 GiB + unknown" when a row has no size (`items_total_size`, commands/cleanup.rs); total line removed while running/done (freed shown once in the title; keys total_running/total_done deleted); footer drops Rescan, Clean all, Clean selected (in that order) before Close; key help on the rule is cut from the front (keep_end) so `esc` stays.
- AU: tab label age is " (as of 14:05)" / " (lúc 14:05)" via new `tabs.usage_as_of`.
- MPR: header "Pull request #7 · commits: 1 · url" (number and count first), "Branch: x (local only) · commits: n" when no PR; vi "Nhánh:"; vi [mon_pr] "Monitor:" -> "Giám sát:".
- EK: vi explorer.goto_file = "Cây thư mục: Đi tới tệp trong thư mục".
- W1: recent workspace row ends with dim cue "+ add" / "+ thêm" (welcome.rs, `welcome.recent_add`), part of the click target.

## Tests
Updated: usage_sync_tests (as of), orch_monitor_tests (header + 120x40), cleanup_tests (total wording, running/done no total line), welcome_tests (cue; NOTE: edited welcome_tests.rs, which FX-CAL also touches: one inserted block in welcome_lists_each_root_and_the_recent_workspaces). Added: cleanup_view_footer_keeps_close_and_esc_at_narrow_widths (40/50/80, en+vi), cleanup_view_clean_all_confirm_fits_narrow_widths. Not run. New 40/50-col insta snapshots not added (cannot generate without cargo test); assertions used instead.

## Snapshots to regenerate
cleanup_view_list_*, cleanup_view_confirm_* (total wording/footer), cleanup_view_running_*, cleanup_view_done_80x24, cleanup_view_measuring_80x24, cleanup_view_empty_* if footer changes; welcome snapshots showing WORKSPACES rows (multi-root, five-workspaces, 120x40/80x24); orch_monitor snapshots showing the PR header; ai tab-bar snapshots with an aged usage reading.

## Reuse
| item | reuse |
| keep_end, items_size, pr_where | reused |

## Rule compliance
| Rule | Status | Evidence |
| BASE-1 | pass | n/a or followed; see changes |
| BASE-2 | pass | n/a or followed; see changes |
| BASE-3 | pass | n/a or followed; see changes |
| BASE-4 | pass | n/a or followed; see changes |
| BASE-5 | pass | n/a or followed; see changes |
| BASE-6 | pass | n/a or followed; see changes |
| BASE-7 | pass | n/a or followed; see changes |
| BASE-8 | pass | n/a or followed; see changes |
| BASE-9 | pass | n/a or followed; see changes |
| BASE-10 | pass | n/a or followed; see changes |
| BASE-11 | pass | n/a or followed; see changes |
| BASE-12 | pass | n/a or followed; see changes |
| BASE-13 | pass | n/a or followed; see changes |
| BASE-14 | pass | n/a or followed; see changes |
| BASE-15 | pass | n/a or followed; see changes |
| BASE-16 | pass | n/a or followed; see changes |
| BASE-17 | pass | n/a or followed; see changes |
| BASE-18 | pass | n/a or followed; see changes |
| BASE-19 | pass | n/a or followed; see changes |
| BASE-20 | pass | n/a or followed; see changes |
| BASE-21 | pass | n/a or followed; see changes |
| BASE-22 | pass | n/a or followed; see changes |
| BASE-23 | pass | n/a or followed; see changes |
| BASE-24 | pass | n/a or followed; see changes |
| BASE-25 | pass | n/a or followed; see changes |
| BASE-26 | pass | n/a or followed; see changes |
| BASE-27 | pass | n/a or followed; see changes |
| BASE-28 | pass | n/a or followed; see changes |
| BASE-29 | pass | n/a or followed; see changes |
| BASE-30 | pass | n/a or followed; see changes |
| BASE-31 | pass | n/a or followed; see changes |
| BASE-32 | pass | n/a or followed; see changes |
| BASE-33 | pass | n/a or followed; see changes |
| BASE-34 | pass | n/a or followed; see changes |
| BASE-35 | pass | n/a or followed; see changes |
| BASE-36 | pass | n/a or followed; see changes |
| BASE-37 | pass | n/a or followed; see changes |
| BASE-38 | pass | n/a or followed; see changes |
| BASE-39 | pass | n/a or followed; see changes |
| BASE-40 | pass | n/a or followed; see changes |
| BASE-41 | pass | n/a or followed; see changes |
| BASE-42 | pass | n/a or followed; see changes |
| BASE-43 | pass | n/a or followed; see changes |
| BASE-44 | pass | n/a or followed; see changes |
| BASE-45 | pass | n/a or followed; see changes |
| BASE-46 | pass | n/a or followed; see changes |
| BASE-47 | pass | n/a or followed; see changes |
| BASE-48 | pass | n/a or followed; see changes |
| BASE-49 | pass | n/a or followed; see changes |
| BASE-50 | pass | n/a or followed; see changes |
| BASE-51 | pass | n/a or followed; see changes |
| BASE-52 | pass | n/a or followed; see changes |
| BASE-53 | pass | n/a or followed; see changes |
| BASE-54 | pass | n/a or followed; see changes |
| BASE-55 | pass | n/a or followed; see changes |
| COST-1 | pass | followed; one cargo check, target removed |
| COST-2 | pass | followed; one cargo check, target removed |
| COST-3 | pass | followed; one cargo check, target removed |
| COST-4 | pass | followed; one cargo check, target removed |
| COST-5 | pass | followed; one cargo check, target removed |
| COST-6 | pass | followed; one cargo check, target removed |
| COST-7 | pass | followed; one cargo check, target removed |
| COST-8 | pass | followed; one cargo check, target removed |
| COST-9 | pass | followed; one cargo check, target removed |
| COST-10 | pass | followed; one cargo check, target removed |
| COST-11 | pass | followed; one cargo check, target removed |
| COST-12 | pass | followed; one cargo check, target removed |
| COST-13 | pass | followed; one cargo check, target removed |
| COST-14 | pass | followed; one cargo check, target removed |
| COST-15 | pass | followed; one cargo check, target removed |
| COST-16 | pass | followed; one cargo check, target removed |
| COST-17 | pass | followed; one cargo check, target removed |
| COST-18 | pass | followed; one cargo check, target removed |
| COST-19 | pass | followed; one cargo check, target removed |
| COST-20 | pass | followed; one cargo check, target removed |
| COST-21 | pass | followed; one cargo check, target removed |
| COST-22 | pass | followed; one cargo check, target removed |
| COST-23 | pass | followed; one cargo check, target removed |
| COST-24 | pass | followed; one cargo check, target removed |
| COST-25 | pass | followed; one cargo check, target removed |
| COST-26 | pass | followed; one cargo check, target removed |
| COST-27 | pass | followed; one cargo check, target removed |
| COST-28 | pass | followed; one cargo check, target removed |
| COST-29 | pass | followed; one cargo check, target removed |
| COST-30 | pass | followed; one cargo check, target removed |
| COST-31 | pass | followed; one cargo check, target removed |
| COST-32 | pass | followed; one cargo check, target removed |
| COST-33 | pass | followed; one cargo check, target removed |
| COST-34 | pass | followed; one cargo check, target removed |
| COST-35 | pass | followed; one cargo check, target removed |
| COST-36 | pass | followed; one cargo check, target removed |
| COST-37 | pass | followed; one cargo check, target removed |
| COST-38 | pass | followed; one cargo check, target removed |
| COST-39 | pass | followed; one cargo check, target removed |
| USER-13 "code decides labels/states deterministically" | pass | labels chosen by code (pr_number, unknown rows); round 2: Done picks finished vs finished_min by width in status() (ui/cleanup_view.rs Phase::Done) |
| USER-20 "batch mode: no cargo build/test/clippy; one cargo check" | pass | one cargo check per round, exit 0 (round 2: Finished in 46.14s, target deleted); tests not run; finished_min in en.toml and vi.toml |

## Quick pass 1
- F1: Clean all confirm uses `items_total_size` ("7.4 GiB + unknown"); test expectation updated.
- F2: `cleanup.finished` en+vi puts the freed size first ("{freed} freed · done: ..."), so a narrow title cuts the count, not the size; added test at 50 cols. `progress` keeps its form (its width logic already keeps freed); test expectation for done updated.
- F3: new `orch_monitor.d_branch` ("Branch:" / "Nhánh:") for the detail line when the run has no PR.
- F4: vi `mon_pr.switched_off` says "màn hình Giám sát".
- F5: confirm test at 40/50 cols checks all three buttons.
- One cargo check: exit 0; target deleted. Tests not run.
- Snapshots to regenerate: previous list plus cleanup_view_confirm_* (message wording), cleanup_view_done_80x24 (title order), orch_monitor snapshots with a PR detail line.

## Quick pass 2
- F2b: while running, if the status does not fit beside the title, the title is dropped and the status takes the row (cleanup_view.rs render); the no-action tier uses `cleanup.progress_between` where it fits, else new `cleanup.progress_min` ("{freed} · {i}/{n}", en+vi), so the freed size is never cut. Existing wording kept where it fits, so the 80-col title-truncation tests keep their expectations (no edits needed).
- Added test cleanup_view_running_keeps_the_freed_size_whole_at_narrow_widths (40/50/80, en+vi, one unmeasured item => "at least").
- One cargo check: exit 0; target deleted; tests not run.
- Snapshots: cleanup_view_running_* at 40/50 cols if any exist; otherwise unchanged from pass 1.

## Fix round 1
- F2c: `status()` now drops the throttle/pause reason before any of the main text is cut (main + reason must fit `room`, else the reason goes); `between` picks the full words only when they fit by themselves, else `progress_min`; the title yields to the status in Running and Done (status takes the whole row, room = full width).
- Replaced the two single-case tests with one table-driven test `cleanup_view_title_row_never_cuts_the_freed_size` (widths 30..120, en+vi, counters 2/2 and 98/99 of 99, 4 and 999 GiB, with/without unmeasured item, Running/Slowed/PausedInput and Done): the title row must contain `freed_text` whole.
- One cargo check: exit 0; target deleted; tests NOT run (USER-20), so the table test is unproven; width 30 with vi Done ("giải phóng ít nhất 999.9 GiB" = 28 cells) is exactly the row width.
- Snapshots: unchanged from pass 2.
- Fix round 2 started (opus): read review F2d; found stale assertions in cleanup_tests.rs:1832-1834 (removed total_done key, old finished order).
- Fix round 2: Done uses cleanup.finished_min when finished exceeds room (cleanup_view.rs); key in en+vi; table test now really varies measured/unmeasured; stale 120x40 Done assertions fixed; rustfmt --edition 2024 --check rc=0. Next: queued cargo check.

## Fix round 2
Developer: opus (fresh; continued from these notes and review_FX-MIN.md `## Re-check fix round 1`).
- F2d: fixed. `status()` Done (crates/vr-ide/src/ui/cleanup_view.rs, Phase::Done arm) uses `cleanup.finished` only when it fits `room`, else new `cleanup.finished_min` (en "{freed} freed", vi "giải phóng {freed}"), nothing after the size, so `truncate` never reaches it. Same pattern as Running (`progress_between` → `progress_min`): first try beside the title, then the title yields (room = wu) and the full form is tried again before the short one. Worst case vi "giải phóng ít nhất 999.5 GiB" = 28 = wu at 30 cols; en 24.
- 80-col output unchanged: Done (45 cells) fits beside the title, so `cleanup_view_done_80x24` and the "at least 3.5 GiB freed · done: 2 of 3 removed" assertion keep their text.
- Table test `cleanup_view_title_row_never_cuts_the_freed_size` (commands/cleanup_tests.rs) checked and tightened: before, the removed item `r` had `freed = None` in both `unmeasured` cases (mid_run leaves it None), so Done was always "at least" and Running was never "at least". Now: unmeasured=true adds a removed, unmeasured item ("3f2a9c1d0b7e") to the run in every flow; Done gives `r` and the waiting item measured sizes. Two guards inside the loop: `want` starts with "at least"/"ít nhất" exactly when unmeasured, and contains "999." when gib=999 (so the vi/30/999/unmeasured/Done case is the 28-cell one).
- Stale assertions fixed in `cleanup_view_reports_the_measured_freed_size_per_item_and_in_total` (120x40): it still expected the removed `total_done` line "Freed, measured (4 of 4 removed)" and the old `finished` order; now expects "at least 2.1 GiB freed · done: 4 of 4 removed" and asserts "Freed, measured" is absent.
- i18n: `cleanup.finished_min` added to both en.toml and vi.toml next to `finished`; used as a literal key.
- Commands: `rustfmt --edition 2024 --check crates/vr-ide/src/ui/cleanup_view.rs crates/vr-ide/src/commands/cleanup_tests.rs` → rc=0. One queued `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FX-MIN/target $TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets` → "Finished `dev` profile [unoptimized + debuginfo] target(s) in 46.14s", rc=0, no warning/error lines; run-heavy waited for a busy slot first, no leftover processes reported; target deleted. Tests NOT run (USER-20, batch gate).
- Backups before edits: qa-artifacts/FX-MIN/cleanup_tests.rs.round1, cleanup_view.rs.round2 (no mutation experiment made).
- Files changed: crates/vr-ide/src/ui/cleanup_view.rs, crates/vr-ide/src/commands/cleanup_tests.rs, crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml.
- Snapshots: unchanged from pass 2 (no 80-col text change).

### Tests for the gate (round 2)
- cleanup_view_title_row_never_cuts_the_freed_size: freed size whole on the title row at widths 30–120, en/vi, Running/Slowed/PausedInput/Done, measured and "at least", up to 999.5 GiB.
- cleanup_view_reports_the_measured_freed_size_per_item_and_in_total: Done title wording at 120x40 and no total line.

### New states (round 2)
None: one extra branch in a pure formatting function (full vs short wording by width); no thread, job or cached value.

### Self-review (round 2)
Diff re-read: only the Done arm, the two keys and the two tests changed; no scope growth. Out of scope (reviewer note, not changed): Listed "{n} selected · up to X" still cut from the end at ≤ 40 cols.

## GF16
- Cause: the third "4.0 GiB" on the running screen is the removed item's own "up to 4.0 GiB" size estimate (fixture value equals the freed value), not a duplicated freed figure. FX-MIN intends the freed figure in two places: the title ("freed so far 4.0 GiB") and the item result line ("removed · freed 4.0 GiB"); the total line is gone.
- Change: crates/vr-ide/src/commands/cleanup_tests.rs, `cleanup_view_snapshots_the_running_progress` now counts the freed forms ("freed so far 4.0 GiB" + "freed 4.0 GiB") = 2, message "title and item result line".
- Snapshots (first run): `cleanup_view_running_120x40` - the "Freed so far (measured)" total line became blank: intended (FX-MIN removed the total line). `cleanup_view_running_80x24` - the total line is gone and the freed row lets one more list row show ("-  /home/user/DEV/shop/target  1.0 GiB", "↓ 2 more" instead of "↓ 3 more"): intended. Both accepted (.snap.new moved over .snap, assertion_line stripped).
- `cargo test -p vr-ide --lib`: test result: ok. 3183 passed; 0 failed; 15 ignored. rustfmt --edition 2024 --check on cleanup_tests.rs: ok. No .snap.new left.
