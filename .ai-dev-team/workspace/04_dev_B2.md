# B2 — "claude used 90%" notice stays forever (bug, mode bug)

Worktree `.claude/worktrees/b2` (branch team/b2, base 465d7f3). Not staged, not committed.
Tools available: Bash, Read, Edit, Write, Skill, Agent, Artifact, ToolSearch, SubagentHandback.

## Source of the text
- `crates/vr-ide/src/ai/usage.rs` `warn_high` (called from `ai/mod.rs` `read_usage` after each new
  claude statusLine report): `"{who} used {N}% of its {5-hour|weekly} limit (resets HH:MM)"`, shown in
  the notice row (bottom-left, above the status bar). Not text echoed from the claude CLI.

## Spec / decisions
- AC-4 (A4a): at `WARN_PERCENT` (90) a window gets the warning colour in the tab and one notice,
  once per window (a new reset time is a new window). A4a QC addendum: the notice goes once its
  window's reset passed (`roll_over`). Nothing said how long the notice stays otherwise.

## Root cause
`warn_high` pushed the notice with `app.warn` = `NoticeLevel::Warning` with `expires: None`
(warnings stay until Escape). The only automatic removal was `roll_over` at the window's reset:
up to 5 h for the 5-hour window, up to 7 days for the weekly one, never for a report without a
reset time (or a reset > 35 days ahead, dropped by `parse_window`), and never for a session that
was closed (its `high_warned.shown` goes with it). With focus in the AI pane, Escape goes to the
tool, so the user had no obvious way to dismiss it -> "stays forever".

## Fix (choice for the leader's decisions.md)
- The 90 % notice is now a timed warning: `usage::USAGE_WARN_TTL` = 15 s (same length as the
  existing timed warning `KEYBOARD_NOTICE_TTL`), pushed with `push_notice` (warning level kept).
  The tab keeps the live percent in the warning colour, so the notice is news, not a standing
  message. Once per window is unchanged: later reports of the same window never re-show it; a new
  window (new reset time) or a switch to another account (D36 `new_account`) shows it again.
  `roll_over` still removes it at the reset if it is somehow still there.
- Proposed decision line: "B2: the 90 % usage notice is a 15 s timed warning (once per window as
  AC-4); the live percent stays in the tab's warning colour."
- Not done (option for the user): re-warn at a higher level within the same window (e.g. 95 %/100 %).

## Files changed
- `crates/vr-ide/src/ai/usage.rs` — `USAGE_WARN_TTL`, timed notice in `warn_high`.
- `crates/vr-ide/src/ai_tests.rs` — test `usage_warning_expires_and_returns_only_for_a_new_window`.

## Evidence
- Red (before the fix, constant only): `cargo test -p vr-ide --lib -- usage_warning_expires notice_once_at_90`
  `test ai_tests::usage_warning_expires_and_returns_only_for_a_new_window ... FAILED`
  `the warning expired: ["claude used 90% of its 5-hour limit (resets 15:35)"]` — `1 passed; 1 failed`.
- Green: `cargo test -p vr-ide --lib -- usage notice` -> `test result: ok. 95 passed; 0 failed`;
  `cargo test -p vr-ide --lib -- ai_switch limit` -> `test result: ok. 140 passed; 0 failed`.
- Real `--tui` replay (`qa-artifacts/B2/replay_b2.py`, fake claude `qa-artifacts/B2/fakebin/claude`
  reporting 5h 92 %, throwaway HOME / VR_IDE_STATE_DIR / XDG_* under `qa-artifacts/B2/t-*`; no real
  claude; user's state untouched):
  - before = installed `~/.cargo/bin/vr-ide` (master 21:21):
    `+2s notice rows: ['claude@beta used 92% of its 5-hour limit (resets 23:38)  (click)']`
    `+25s notice rows: ['claude@beta used 92% of its 5-hour limit (resets 23:38)  (+1 more · click)']`
  - after = `target-b2/debug/vr-ide`:
    `+2s notice rows: ['claude@beta used 92% of its 5-hour limit (resets 23:38)  (click)']`
    `+25s notice rows: []`, tab still `1 claude@beta 5h 92% wk 18% x`.
  - Screens: `qa-artifacts/B2/t-{before,after}/0{1,2}-*.txt`.
- Guard: the first run failed on `cargo fmt --check` (the new test's line wrapping) -> rustfmt on the two files ->
  rerun `run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p vr-ide --lib -- usage_warning_expires notice_once_at_90'`:
  `Finished dev profile … 1m 46s`, `test result: ok. 2 passed; 0 failed`, exit 0 (`qa-artifacts/B2/guard.out`).
- Seen in the before replay, not looked into: `(+1 more · click)` at +25 s, so a second notice was waiting behind the warning.
- Nothing left running: both replays quit with ctrl+q + SIGTERM + waitpid; pgrep shows none.
  `target-b2` deleted at the end (USER-8).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (reproduce first, related tests only) | pass | red test before fix, filtered related runs |
| BASE-14 no sleep polling | pass | long runs as background tasks |
| BASE-15 own pids only | pass | only the replay's own child killed |
| BASE-19 notes | pass | this file |
| BASE-25 guard | pass | last line |
| COST (run-heavy, stop what started) | pass | run-heavy for build/guard; nothing running |
| REAL | pass | --tui replay before/after |
| USER-2 | pass | no stage/commit |
| USER-7 | pass | real render with fake claude, temp state dir |
| USER-8 | pass | target-b2 removed |

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings

## Post-merge fix (worktree `.claude/worktrees/b2-fix`, branch team/b2-fix; master 6bb4db2 merged in cleanly, P2-5 included)
Master's post-merge `cargo test -p vr-ide` had 6 failures (log `scratchpad/pm-b2.out`). None came from B2's notice TTL.
- 5 AI limit tests (`ai_switch_tests::{all_limited_names_the_earliest_reset, switches_to_next_working_account_and_resumes,
  the_wait_uses_the_reports_second_of_the_shown_reset}`, `ai_tests::{ai_limit_counts_after_a_quiet_second_with_one_notice_per_event,
  ai_limit_without_a_reset_is_recorded_for_an_hour}`) depend on the time of day. Their fake claude prints a fixed `resets 3pm` and
  tests run in UTC (`Zone::local()` is `Zone::utc()` under cfg(test)). Between 15:00 and 16:00 UTC (22:00–23:00 +07) `limits::local_time` reads
  3pm as the limit that just passed (`PAST_GRACE` 3600 s), and `parse_when` drops it as out of range. That leaves no reset: a guessed 1 h limit,
  no "(resets …)", no wait to the minute. They failed in the same way on the 32ad5c2 sources (before B2), run at 22:11 +07:
  `0 passed; 5 failed`. Production behaviour is right, so the tests are fixed instead: the new `ai_tests::screen_reset()` gives a reset 40 minutes from now
  (`3:40pm` on screen / `15:40` in notices), and `with_screen_reset()` puts it into `LIMIT_AGENT` and the switch tests' `AGENT`.
  The "(resets HH:MM)" assertion uses it. The tests are not weaker: they still assert the parsed reset; it is just always in the future.
  "Earlier than the 1 h guess" in `ai_limit_without_a_reset_is_recorded_for_an_hour` now always holds.
- `place_audit_tests::place_audit_no_file_rises_above_its_baseline`: `orch/store.rs` (P2-2) makes local fs calls on the repo's team
  state folder. Added to `LOCAL_STATE` with `orch/heavy.rs` and `orch/watchdog.rs` (P2-5 merged in: 66 and 6 audited-pattern lines).
  Reason line: orchestrator local-only by design (SEC-O13). `orch/mcp.rs` and `orch/peer.rs` were left to P2-6's MARKED change.
- Files: `crates/vr-ide/src/ai_tests.rs`, `crates/vr-ide/src/ai_switch_tests.rs`, `crates/vr-ide/src/place_audit_tests.rs`. Not staged or committed.
- Evidence: whole `run-heavy.sh cargo test -p vr-ide` at 22:14–22:19 +07, inside the failing UTC hour:
  `test result: ok. 1787 passed; 0 failed; 8 ignored` (lib) and every integration binary `0 failed`.
  Guard `run-heavy.sh sh -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'`: `Finished dev profile … 3m 03s`, exit 0
  (`qa-artifacts/B2/guard-fix.out`). `target-fix` deleted. An orphaned test binary from a stopped run (pid 1958576, mine) was killed by pid; nothing is left running.

- Quick pass (review minor, on top of b2282ee): `screen_reset()` is now computed once per test. `with_screen_reset(script, on_screen)` takes the value and the new `limit_app_at(&reset)` passes it, so the script and the "(resets HH:MM)" assertion read the same minute (no other test called it twice; switch `setup` calls it once). `run-heavy.sh sh -c 'cargo test -p vr-ide --lib -- ai_tests:: ai_switch_tests:: && <guard>'`: `test result: ok. 129 passed; 0 failed`, clippy `Finished`, exit 0 (`qa-artifacts/B2/quickpass.out`). target-fix deleted.

BASE-25 ok: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
