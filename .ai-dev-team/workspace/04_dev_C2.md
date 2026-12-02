# T C2 — Welcome calendar block (fe)

Worktree: .claude/worktrees/c2, branch c2-task at 36deb30 (= master, clean).

## Progress
- Read common.md, board row, AC-18, D53–D56, D61, D62, D77, user rules, capabilities (vr-almanac).
- Red tests written in crates/vr-ide/src/ui/tests/welcome_tests.rs (calendar section).
- (resume 16:4x) Previous session left: Cargo dep vr-almanac, calendar code in welcome.rs (local_date, test clock, almanac_day cache, date_line, CalItem/fit layout, calendar_block) not yet wired; tests as above. Worktree fast-forwarded to master 62e6ceb (D60; master drift only vr-remote).
- Wired: calendar_block under RSS in right_column (and under 'monitor: Linux only'); compact date line at pen row 1. Running cargo test -p vr-ide welcome (first build).
- rustfmt on changed files; welcome snapshots regenerated once (INSTA_UPDATE=always). Next: whole package + guard.
- whole package run 1: 1260 pass / 19 snapshot fails in other screens with the welcome behind (diffs only calendar lines, checked); accepted those .snap.new by mv; guard exit 0. Rerunning whole package.
- run 2 showed 12 more tests (insta stops at a test's first snapshot); collected all with INSTA_FORCE_PASS, diffs only calendar/date lines, accepted (20 files). Final whole-package run next.
- Final whole-package run green; notes completed below.

## Summary
- Files changed: Cargo.lock; crates/vr-ide/Cargo.toml (`vr-almanac = { path = "../vr-almanac" }`); crates/vr-ide/src/ui/welcome.rs (calendar code + wiring in `right_column` and `compact`); crates/vr-ide/src/ui/tests/welcome_tests.rs (9 calendar tests); 30 snapshot files (10 welcome_* + 20 other screens that render the welcome behind a panel/popup: slash, terminal, terminal_right, ai_view, render_empty_project).
- Layout decisions:
  - 120x40 / 80x24 (two columns): the block sits in the free right column under VR-IDE/RSS — blank row, `LỊCH` rule, then parts by priority: date+lunar, can chi, tiết+hoàng/hắc đạo, giờ tốt, trực/sao/xung tuổi, saying, nên, kiêng, xuất hành. `fit()` gives every part its smallest form by priority, then spends spare rows on larger forms; a part that does not fit is left out, never clipped; the bottom row/status bar is never drawn on. 120x40 shows everything (AC-18 full); 80x24 shows the compact form (date, Ngày/Tháng, tiết+đạo, giờ tốt names, trực/sao, xung tuổi).
  - 40x12 (compact, one column): no free row exists except the blank row under the name line, so the block is ONE date line there (`Thứ tư 01/01/2025  ÂL 2/12/2024`), shortening to `T4 …`, then `dd/mm/yyyy  ÂL d/m`, then the solar date alone — never clipped. Meters, AI button (D77) and hints keep their rows (test `the_compact_welcome_shows_one_date_line_and_keeps_the_rest`).
  - D62: `Almanac::try_for_date` on the local date (`local_date` with `Zone::local()`); out of range → solar date + "không có lịch âm" (two columns) or solar date only (40x12); invalid dates never panic.
  - Injectable clock: `today()` reads a per-thread test date (`set_today`, default `TEST_TODAY`) under cfg(test), the real clock otherwise; the almanac day is cached per date (the screen redraws each second).
- Deviation: dependency written as a path dep in crates/vr-ide/Cargo.toml (scope named that file only); the workspace convention would be `vr-almanac.workspace = true` with an entry in the root `[workspace.dependencies]` — leader may want that one-line move.
- Out of scope noticed: guard prints `unused dependency vr-remote` manifest warnings for crates/vr-ide/Cargo.toml:21,42 (pre-existing, exit 0).

## Commands (trimmed)
- `cargo test -p vr-ide welcome` (after regeneration): `test result: ok. 44 passed; 0 failed; ... 1242 filtered out`
- `run-heavy.sh cargo test -p vr-ide` final (qa-artifacts/C2/pkg3.txt): lib `1279 passed; 0 failed; 7 ignored`; main 0; desktop_cli 3 passed; login_helper 4 passed; statusline_helper 4 passed; no .snap.new left.
  - Earlier runs: run 1 1260 passed / 19 failed, run 2 1267/12 — all failures were snapshots of other screens with the welcome behind (insta stops at a test's first failing snapshot, hence two rounds); every diff line checked to be calendar/date text only, then accepted.
- Guard as written: `cargo fmt --all --check && run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings` → `Finished dev profile ... guard exit 0` (qa-artifacts/C2/guard.txt; ran after the last code edit — later steps changed only snapshot files); `cargo fmt --all --check` re-run at the end: ok.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| lunar date, can chi, hours, sayings | capabilities.md `## vr-almanac` | reused `Almanac::try_for_date`, `Day` API |
| local date from clock + zone | `grep civil_from_days`, `Zone` in ai/limits.rs | reused `ai::usage::{now_secs, civil_from_days}`, `ai::limits::Zone::local/offset` |
| column drawing, rules, right-aligned text | welcome.rs `Pen` | reused `Pen::put/put_right/rule`, `text_width`, `Palette` |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-18 | pass | tests `the_calendar_block_shows_the_whole_day_at_120x40`, `the_calendar_block_has_a_compact_form_at_80x24`, `the_compact_welcome_shows_one_date_line_and_keeps_the_rest`, `a_leap_month_is_marked`; snapshots welcome_{120x40,80x24,40x12} ×{folder,no folder,multi root} |
| D53 | pass | 120x40 snapshot shows solar, lunar, can chi d/m/y, tiết, hoàng/hắc đạo, giờ tốt, xung tuổi, nên/kiêng, saying |
| D54 | pass | sao (28 tú, tốt/xấu), xung tuổi, Hỷ/Tài thần directions in 120x40 snapshot; no personal content |
| D55 | pass | calendar strings Vietnamese (almanac names); no new English UI string added beyond the existing English welcome |
| D56 | pass | files disjoint from remote work (only vr-ide welcome + snapshots) |
| D61 | pass | values come from vr-almanac unchanged (Tây Bắc for Canh day in snapshot) |
| D62 | pass | welcome.rs `almanac_day` uses `try_for_date`; test `a_date_outside_the_almanac_shows_the_date_and_says_so` (2250, 2025-02-30, 1x1) |
| D77 | pass | AI button kept at 40x12 with/without folders (welcome_40x12 / multi_root_40x12 / no_folder_40x12 snapshots) |
| USER-2 | pass | terminal render only; snapshots are the terminal view |
| USER-3 | pass | no mockup round; built directly, design QA reviews snapshots |
| BASE-1 | pass | diff: welcome.rs, its tests, snapshots, vr-ide Cargo.toml/Cargo.lock |
| BASE-3 | pass | calendar tests written first (notes line 2; they call `local_date`/`set_today`, absent at 36deb30 → compile-red) |
| BASE-4 | pass | Commands section above |
| BASE-5 | pass | package tests + clippy via run-heavy.sh; nothing left running |
| BASE-6 | pass | English code/comments, why-comments only (welcome.rs calendar section) |
| BASE-8 | pass | new dep is the in-repo crate vr-almanac (C1), required by AC-18 |
| BASE-10 | pass | `welcome` filter during work; whole package only as the brief asked (repeated twice for snapshot fallout, see Commands) |
| BASE-11 | pass | worktree advanced with `git merge --ff-only master` (no stash/checkout) |
| BASE-14 | pass | long runs as background tasks, turn ended, no polling |
| BASE-15 | pass | only own background tasks; none running |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | progress lines above |
| BASE-24 | pass | no git add/commit |
| BASE-25 | pass | guard as written, exit 0 (qa-artifacts/C2/guard.txt) |
| BASE-32 | pass | D53–D56, D61, D62, D77 rows above |
| BASE-35 | pass | USER-2, USER-3 rows; USER-1/4/5/6/7 n-a below |
| BASE-38 | pass | `rustfmt --edition 2024` on welcome.rs + welcome_tests.rs only |
| BASE-51 | pass | backup qa-artifacts/C2/welcome.rs.pre-wire before wiring; no experiment/mutation left (wiring is the real change) |
| COST-1 | pass | heavy runs via run-heavy.sh |
| COST-3 | pass | no sleep/polling |
| COST-4 | pass | no workspace full-suite run; one package (vr-ide) only |
| COST-8 | pass | batched reads/edits |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set = welcome filter + every package test (covers all files naming welcome) |
| COST-13 | pass | artifacts in qa-artifacts/C2/ |
| COST-15 | pass | each snapshot file written once (welcome_* via INSTA_UPDATE=always after the code was final; other screens collected with INSTA_FORCE_PASS and accepted once) |
| COST-16 | pass | run logs in qa-artifacts/C2/pkg*.txt, guard.txt |

n-a: BASE-2 (no API contract) · BASE-7 (no commit) · BASE-9 (no input boundary/secret; render only) · BASE-12, BASE-13, BASE-29, BASE-31, BASE-40, BASE-41 (no other repo, untracked deletion, browser, container or outward write) · BASE-17 (no toolchain install) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (no new config/env names) · BASE-23 (one entry path: welcome render) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-44 (no shared data, fakes) · BASE-28 (no third-party code) · BASE-33, BASE-48 (no external system state) · BASE-34 (nothing blocked) · BASE-36 (within app scope) · BASE-37 (not a runtime defect fix) · BASE-39 (no schema) · BASE-42 (no test settings) · BASE-43 (no access rule) · BASE-45 (AC-18 text unchanged in spec) · BASE-46 (no runtime walk) · BASE-47 (no value-computation fix) · BASE-49 (no installed program probed) · BASE-50 (developer, not verifier) · COST-2, COST-5, COST-6, COST-7, COST-11, COST-12, COST-14, COST-17–22 (no browser/e2e/CI/audit/leader/qc work) · USER-1, USER-4, USER-5, USER-6, USER-7 (no keys, system settings, approvals or AI-session switching)

## Quick pass 1
- Finding 1 fixed: root `Cargo.toml` `[workspace.dependencies]` gains `vr-almanac = { path = "crates/vr-almanac" }`; `crates/vr-ide/Cargo.toml` uses `vr-almanac.workspace = true`. Cargo.lock unchanged.
- Finding 2 fixed: `assertion_line:` header removed from the 39 C2 snapshots that had it (perl -pi on `git show e6bd82e --name-only` .snap list).
- `INSTA_UPDATE=no cargo test -p vr-ide`: lib 1279 passed/7 ignored; main 0; desktop_cli 3; login_helper 4; statusline_helper 4; doctests 0. All ok.
- Guard as written: fmt --check ok; clippy --workspace --all-targets -D warnings finished ok (2 manifest warnings about unused vr-remote dependency, not from this change).

| Rule | Status | Evidence |
|---|---|---|
| BASE-25 | pass | guard run as written, workspace-wide |
| BASE-38 | pass | no cargo fmt --all rewrite; only perl on changed files; fmt --check clean |
| COST-15 | pass | no snapshot regenerated; INSTA_UPDATE=no |
| BASE-14 | pass | no waiting loops |
| BASE-15 | pass | nothing started |
| BASE-24 | pass | not staged or committed |
| All other BASE/COST/pack rules | n-a | metadata-only change, no code or new behavior |
