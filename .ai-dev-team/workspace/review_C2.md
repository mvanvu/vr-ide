# Review C2 — Welcome calendar block (code + design QA)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings
[minor] crates/vr-ide/Cargo.toml:23 — path dependency instead of the workspace convention
Scenario: every other internal crate is declared once in the root `[workspace.dependencies]` (Cargo.toml:65-75) and used as `vr-x.workspace = true`; vr-almanac is a path dep here only. No behavior change; a later crate that needs the almanac repeats the path.
Fix: add `vr-almanac = { path = "crates/vr-almanac" }` to the root table and use `vr-almanac.workspace = true`. The leader does it (the task scope named one file), or at merge.

[minor] 39 snapshot files — `assertion_line: N` metadata added
Scenario: the INSTA_FORCE_PASS collection added an `assertion_line:` header line to 39 snapshots that had none. The body diffs are calendar/date text only (checked: removed lines are blank right-column rows, or the row the date line now takes; 46 added lines carry ÂL / Âm lịch / không có), but the header is noise in the diff and in future diffs.
Fix: strip the `assertion_line:` lines (`perl -pi -e 's/^assertion_line: \d+\n//'` on those files); re-run the snapshot tests to see they stay green.

[minor, design] welcome_40x12 (all three) — date line sits flush above the first action row
Scenario: the date takes the only blank row under the name, so the folder / no-folder layouts have no breathing row between name, date and actions. Spec says "date lines only" at 40x12 and D77 keeps the AI button, so there is no free row; this is the cost of the spec. Not a defect; the user decides whether to trade the blank row for something else.

## Checks
- AC-18 at 120x40: solar + weekday, lunar d/m/y (leap marker tested), can chi of day/month/year, tiết, hoàng/hắc đạo, giờ tốt with spans, xung tuổi, nên, kiêng, sao + tốt/xấu, hỷ/tài thần, saying all in the snapshot. Values spot-checked: 01/01/2025 is Thứ tư, âm 2/12/2024, Giáp Thìn.
- 80x24: `fit()` gives each part its smallest form by priority, drops a part that does not fit, never clips (`CalItem::new` filters forms wider than the column; `cut_list` adds `…` only between whole items). Block ends above the status bar; meters, rule and RSS rows untouched (test asserts rule > rss+1 and the last row has no `│`). Saying, nên, kiêng, xuất hành are dropped whole.
- 40x12: one date line at the blank row under the name; forms: full weekday + `ÂL`, then `T4`, then `dd/mm/yyyy  ÂL d/m`, then solar only; `.find(width <=)` so never clipped. Meters, AI button, hints and the folder / no-folder rows unchanged in all three 40x12 snapshots (D77 kept).
- D62: `Almanac::try_for_date` only; out of range shows solar + "không có lịch âm" (or solar only at 40x12); `local_date` saturates the year, no panic; tests for 2250 and 2025-02-30.
- Clock: `today()` is `#[cfg(test)]` thread-local with default 2025-01-01; the non-test build uses `now_secs()` + `Zone::local()` (real zone read once from TZ / /etc/localtime; UTC only under cfg(test), pre-existing). Nothing test-only reaches production.
- Day cache is per thread, keyed by date, so the 1 s redraw does not recompute.
- Vietnamese text: names come from vr-almanac unchanged (Thiên Lao Hắc Đạo, Sâm Thủy Viên, Tây Bắc for Canh, D61); labels (Giờ tốt, Nên, Kiêng, Xuất hành, Hỷ thần, Tài thần, Xung tuổi, LỊCH) are consistent in wide and compact forms; diacritics intact in snapshots. USER-2/USER-3: terminal snapshots only, no mockup round.
- Design QA: alignment is consistent (left column text, right-aligned pieces share the right edge, wrap continuation indented under the first item), nothing truncated without whole-item `…`, the rule style matches the SYSTEM/VR-IDE rules.
- The 20 other-screen snapshots: only the date/calendar rows changed (apart from the metadata finding above); the date line at width 48 (left of the AI panel) fits without touching the panel border.

## Files read
Cargo.lock skipped — generated; crates/vr-ide/Cargo.toml read; crates/vr-ide/src/ui/welcome.rs read (whole diff); crates/vr-ide/src/ui/tests/welcome_tests.rs read (test names and assertions); welcome_* snapshots (120x40, 80x24, 40x12, no_folder 80x24/40x12, multi_root 40x12) read; the other 20 snapshots read as diffs, scanned for removed non-blank content (only the date row and panel rows that the date line replaced).

## Rule check C2
| Rule | Status | Evidence |
|---|---|---|
| AC-18 | pass | snapshots welcome_120x40 / 80x24 / 40x12; welcome.rs:1073-1525 |
| D53 | pass | 120x40 snapshot shows every listed part |
| D54 | pass | sao, xung tuổi, hỷ/tài thần from tables, no personal content |
| D55 | pass | calendar strings Vietnamese |
| D56 | pass | diff touches only vr-ide welcome + snapshots |
| D61 | pass | values unchanged from vr-almanac |
| D62 | pass | welcome.rs `almanac_day` try_for_date; out-of-range test |
| D77 | pass | AI button row kept in the 40x12 snapshots |
| USER-2 | pass | terminal snapshots |
| USER-3 | pass | no mockup round |
| BASE-1 | pass | diff within welcome.rs, tests, snapshots, Cargo files |
| BASE-8 | pass | in-repo crate only (convention note is minor) |
| BASE-16 | pass | reuses civil_from_days, Zone, Pen helpers |
| BASE-38 | pass | notes say rustfmt on changed files |

CHANGES_REQUESTED is not needed: no blocker or major finding.

APPROVED

## Re-review (quick pass 1: minors 1-2)
- Minor 1 fixed: root Cargo.toml:73 adds `vr-almanac = { path = "crates/vr-almanac" }`; crates/vr-ide/Cargo.toml:23 is `vr-almanac.workspace = true`. Same crate and path, Cargo.lock untouched.
- Minor 2 fixed: the diff of the quick pass is only the two Cargo hunks plus 39 deleted `assertion_line:` lines (41 files, 2 insertions, 40 deletions; one file has one deletion beyond the Cargo pair counted); no other snapshot line changed; no snapshot under crates/vr-ide/src carries `assertion_line` any more.
- Nothing new opened. Minor 3 (design, 40x12) stays the user's call.

APPROVED
