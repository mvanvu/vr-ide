# P5-M Phase 5 UI minors (monitor detail, accounts row)
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/p5m
- Files changed: crates/vr-ide/src/ui/orch_monitor.rs, crates/vr-ide/src/ai/usage.rs, crates/vr-ide/src/ai/usage_tests.rs, crates/vr-ide/src/ui/tests/orch_monitor_tests.rs

## U-4
- Change: d_diff and d_rationale labels now `wrap=true`; the marked safety line is `wrap=true` and its `tail` ("  ◀ safety") is appended to the last wrapped row when it fits, else goes on a row of its own (never cut).
- Test: `orch_monitor_narrow_detail_wraps_the_rule_and_the_rationale_label` (80x24, vi, top and bottom scroll; asserts full rule text, "◀ an toàn", "chưa được kiểm tra").
- Expected snapshot changes: `orch_monitor_safety_detail_{dark,light}_80x24` (rule line wraps; label rows wrap). 120x40 snapshots should not change unless the label is wider than the panel. Existing 240-wide assertion "-- never push ... ◀ safety" stays on one row.

## U-10
- Change: new `usage::reset_clock_lang(at, now, zone, lang)`; vi date is `D/M HH:MM` (`2/12 15:10`), en unchanged. `reset_clock` delegates with `Lang::En`, so every other caller is unchanged.
- Test: `ai_usage_reset_clock_lang_dates` in usage_tests.rs (en, vi far date, vi near form).
- OPEN HAND-OFF: the accounts row is drawn in `crates/vr-ide/src/ui/welcome_accounts.rs:202` (`usage::reset_clock(t, now, zone)` in `window()`, which already has `lang`), a P5-W file I must not touch. One-line change for P5-W / the leader: `usage::reset_clock_lang(t, now, zone, lang)` (same at :169-171 `clock`/:220 if the limited-until text should follow). Snapshots that will change after that: welcome accounts vi snapshots showing a weekly reset with a date (and any vi test asserting "Dec ..").

## Checks
- `rustfmt --edition 2024` on the 4 files; `$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets`: `Finished dev profile ... in 38.47s`, no warnings/errors. No cargo test run (USER-20); the new tests and the snapshot updates run at the gate.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no stage/commit/stash/checkout/restore/reset run |
| BASE-24 | pass | no merge conflict, nothing staged |
| COST-8 | pass | edits via Edit/Write tools, no heredoc in notes or code |
| USER-20 | pass | one queued cargo check via run-heavy.sh; no cargo test; snapshots listed above |
| COMPACT | pass | wrapped lines instead of cut at 80x24; vi test asserts content visible (verified at gate, not run) |

## Fix round 1
- [major] `orch_monitor_narrow_detail_wraps_the_rule_and_the_rationale_label`: fixed. Each screen row is now cut at its last `│` (the panel side is kept) before the rows are joined and whitespace is folded, so a wrapped phrase reads whole.
- Check: rustfmt on the test file; one `run-heavy.sh cargo check --workspace --all-targets`: `Finished dev profile ... in 29.55s`, no errors. No cargo test.
- No new states.
