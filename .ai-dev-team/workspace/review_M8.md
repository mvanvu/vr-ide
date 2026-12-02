
## Re-check round 2 (M8, diff ba52316..ac40f7d)
Verdict: APPROVED (1 minor, 1 note)

Round-1 findings: major stale owner handle (closed: `Watch.owner` keyed on `Arc::ptr_eq` + `OrchestratorLock::held()`, monitor_tab.rs toggle; Viewer = no lock; test `monitor_tab_toggle_flips_again_after_the_team_runtime_restarts`, red under mut_owner); `^J` in rows (closed: `row_text`, test `..._multi_line_finding_is_one_row...`); header cut (closed: short `scan HH:MM → HH:MM`, 80x24 snapshots show header whole); mid-word wrap (closed: word-wrap, hard cut only for a longer token); safety band scrolls away (closed: pinned above body, test scrolls 300 times at 80x24 and checks band each step).

Findings
- [minor] crates/vr-ide/src/ui/orch_monitor.rs (counts line) — at 80x24 the counts row is cut: `7 findings · 7 proposals (1 …`, so the "waiting" number is hidden (all 80x24 snapshots). Scenario: user with a waiting proposal on a narrow panel cannot read how many wait from the header. Fix: shorten the counts string at narrow widths (e.g. `7 F · 7 P (1 waiting)`) or drop "findings"/"proposals" words before cutting. COMPACT, wastes information rather than clipping a safety item.
- [minor] test coverage — the first QC's 9 tests are lost and not adopted; I cannot map them. Behaviors with no explicit test seen in this diff: header when the zone is unknown (` UTC` suffix doubles the scan text and may cut the due time; `clock` in orch_monitor.rs). Proposed test name: `orch_monitor_header_with_an_unknown_zone_keeps_both_times_at_80x24` (or accept the cut). Non-blocking.
- Note: Vietnamese header at 80x24 is not snapshotted (only a 240-col text check); label is shorter than English so no risk seen.

## Rule check M8 (round 2)
| Rule | Result | Evidence |
|---|---|---|
| Round-1 findings, red-to-green | pass | table above; 5 new tests + mut_*.log claimed in 04_dev_M8.md; test code read, each asserts the named behavior |
| REAL | pass | tests read the real MonitorStore / Runtime::for_test with real lock; restart test uses app.orch.stop()/step |
| COMPACT | pass (1 minor) | header whole at 80x24 (snapshot line 2); no mid-word wrap (wrap() + test); band pinned (draw_detail, test); counts row cut = minor above |
| SEC-M3 | pass | detail still `sanitize`d before wrap; row_text sanitizes after newline->space; hostile test retained |
| SEC-M10 | pass | viewer path now `lock()==None` -> note, no write; Owner handle only built from the runtime's lock; reopened when lock changes, so no write on a released lock |
| USER-2 | pass | snapshots read: dark/light, 80x24 and 120x40; header, band and `◀ safety` visible; no real --tui render by me |
| USER-5 | n-a | no new keys (the diff adds none) |
| BASE-51 | pass | red proofs per notes: mut_owner, mut_rowtext, mut_header, mut_wrap2, mut_pin, mut_threshold, mut_seen, each restored with cp/cmp; mut_wrap `ww<=w` equivalent, explained |
| COST-15 | pass | heavy runs via run-heavy.sh per notes; I ran none |

## Files read
crates/vr-ide/src/ai/monitor_tab.rs read; ai/monitor_tab_tests.rs read; commands/team.rs read; i18n/en.toml, vi.toml read; ui/orch_monitor.rs read; ui/tests/orch_monitor_tests.rs read; snapshots: safety_detail_dark_80x24, gate_detail_dark_80x24, list_light_80x24 read in full; list_dark_120x40 and finding_detail_dark_120x40 diff read; the other 5 snapshots (list_dark_80x24, list_light_120x40, safety_detail dark/light 120x40, light 80x24) skipped, same header/band rendering path as those read.

## Quick pass 1 (M8, diff ac40f7d..82c0893)
Verdict: APPROVED (0 findings; 1 note)
- Counts minor closed: `counts_short` is used only when the long form does not fit (`width_of > w-2`), leads with the waiting number; test `orch_monitor_counts_keep_the_waiting_number_at_80x24` checks "1 waiting" and that the long form is kept at 240 cols.
- Unknown-zone minor closed: " UTC" once after the due time; if the header still does not fit, title and scan times go on two rows, each cut separately; test `orch_monitor_header_with_an_unknown_zone_keeps_both_times_at_80x24` asserts "10:04 → 10:34 UTC" with no cut.
- vi short form `{waiting} đang chờ · {proposals}Đ · {findings}P`: reads naturally (Đ = đề xuất, P = phát hiện, matching the section names "Đề xuất" / "Phát hiện"); en uses P/F, so the letters differ by language on purpose. Note: no vi snapshot at 80x24 (Vietnamese labels are text-checked at 240 cols only); not blocking.
- Test-only flag: `tests_unknown_zone` is `#[cfg(test)]`, a thread-local Cell (no cross-test leakage), and the `zone()` branch that reads it is `#[cfg(test)]` too; in a production build `zone()` is just `Zone::local()`. It cannot affect production. The test resets the flag after the render (not panic-safe, harmless as it is per-thread).
- Files read: i18n/en.toml, vi.toml, ui/orch_monitor.rs, ui/tests/orch_monitor_tests.rs read; the 5 changed 80x24 .snap files skipped (one-line header/counts changes; the tests above assert the same text).
