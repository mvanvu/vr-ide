# AW-3 dev notes

Task: AW-3 follow-ups of AW-2 (fix mode). Worktree .claude/worktrees/aw3 (team/aw3).

## Progress
- started: read away_stop.rs
- edited away_stop.rs (Stand::Wait, LOCK_WAIT fail-closed), tests added
- gate green (lib 89 passed, away_hook 5 passed), red proofs done, guard exit 0

## Files changed
- crates/vr-ide/src/ai/away_stop.rs: new `Stand::Wait` + `WAITS` list; "your decision" / "your approval" moved from `Free` to `Wait` (asks only after a waiting word in the clause — need, needs, require(s), wait(s), waiting, await(ing), pending, until, till, before, blocked — or when it closes the clause). Hook lock wait is now a deadline `LOCK_WAIT = 5 s` (was 50 x 10 ms); `stop_answer` maps `Err(Busy)` to the block JSON (fail closed, nothing counted, no record written). Screen path keeps one try (`Duration::ZERO` deadline). Module / fn docs updated.
- crates/vr-ide/src/ai_away_stop_tests.rs: 3 negative cases (the review's citations), 2 positive (`ready for your approval.` closes the clause; `on hold until your decision on the region.`), new `the_hook_blocks_uncounted_when_the_lock_stays_busy` (lock held by another thread past LOCK_WAIT -> block, stopped/passed 0, no stops file; holder letting go after 1 s -> normal counted block).
- crates/vr-ide/tests/away_hook.rs: new `the_stop_hook_blocks_uncounted_while_another_process_holds_the_lock` (test process holds the flock, real binary as hook -> block JSON, stopped 0, no ai-away.stops).

## Decisions
- LOCK_WAIT 5 s: Stop entry sets no `timeout`, so claude's default 60 s hook timeout applies; 5 s is well under it and still outlasts most holders. Under load ~50 (QC saw 10-20 s holds) the hook blocks uncounted; the cap is then decided on the next stop.
- "on" / "for" / "with" are not waiting words: "Based on your decision ..." and "Proceeding with your decision ..." must stay reports; "Ready for your approval." still asks because the phrase closes the clause.

## Commands (trimmed real output)
- `run-heavy.sh cargo test -p vr-ide --lib -- away remote_ai_tests` -> `test result: ok. 89 passed; 0 failed; 4 ignored; ... 2905 filtered out`
- `run-heavy.sh cargo test -p vr-ide --test away_hook` -> `test result: ok. 5 passed; 0 failed` (incl. `the_stop_hook_blocks_uncounted_while_another_process_holds_the_lock ... ok`)
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> guard_exit=0
- Red proofs (qa-artifacts/AW-3/red.sh; cp to away_stop.rs.orig, perl mutate, test, cp back, cmp):
  - M1 `Stand::Wait => true` (old Free behaviour): `turns_that_only_report_are_let_end ... FAILED` — `assertion left == right failed: Implemented as per your decision in D174.`; english/vietnamese positives ok. `restored1` (cmp equal).
  - M2 `Err(Busy) => false` (fail open): `the_hook_blocks_uncounted_when_the_lock_stays_busy ... FAILED` (5.01 s, `expect("a busy lock blocks")`); `the_stop_hook_blocks_uncounted_while_another_process_holds_the_lock ... FAILED` (away_hook.rs:208 `expect("a block")`). `restored2` (cmp equal).

## Reuse
| Need | Reused |
|---|---|
| state lock | `away::with_lock` (flock, non-blocking) unchanged |
| test helpers | `on`, `stop_input` (unit), `run`, `stop`, `NUDGE_STOP` (integration) |

Nothing left running: all background commands finished; no servers/watchers started.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: only crates/vr-ide/src/ai/away_stop.rs, src/ai_away_stop_tests.rs, tests/away_hook.rs (the two brief items) |
| BASE-2 | pass | brief items 1 and 2 implemented as written: Stand::Wait (away_stop.rs `WAITS`), fail-closed `Err(Busy) => true` in `stop_answer`; screen path single try kept |
| BASE-3 | pass | tests: `turns_that_only_report_are_let_end` (+3), `turns_that_ask_the_user_are_found_in_english` (+2), `the_hook_blocks_uncounted_when_the_lock_stays_busy`, `the_stop_hook_blocks_uncounted_while_another_process_holds_the_lock` |
| BASE-4 | pass | red proofs M1/M2 FAILED then restored (cmp) — see Commands; green: lib 89 passed, away_hook 5 passed |
| BASE-9 | pass | guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> guard_exit=0 (qa-artifacts/AW-3/guard.log) |
| BASE-10 | pass | only the gate's related sets ran (`--lib -- away remote_ai_tests`, `--test away_hook`), no full lib |
| BASE-14 | pass | long runs as background tasks; no sleep/poll loops |
| BASE-15 | pass | no pkill/killall/shared-daemon stop; nothing started outside run-heavy |
| BASE-16 | pass | `## Reuse` table: away::with_lock and existing test helpers reused |
| BASE-17 | pass | no SDK/tool installed |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at start with progress lines (`## Progress`) |
| BASE-24 | pass | nothing staged or committed (`git status --short`: 3 files ` M`) |
| BASE-34 | pass | one guard denial (COST-8, python heredoc) honoured: switched to the Edit tool, no workaround |
| COST-8 | pass | edits via Edit tool after the guard denial |
| COST-9 | pass | nothing left running: all background tasks finished, no servers/watchers/browsers |
| COST-13 | pass | throwaway files only in $TEAM_WS/qa-artifacts/AW-3 (red.sh, logs, away_stop.rs.orig, target) |
| USER-13 "vr-ide code is the main decision maker (decides everything it can instead of claude)" | pass | the hook decides the busy-lock case in code (block uncounted), not left to the model; away_stop.rs `stop_answer` |
| USER-19 "while away, vr-ide itself must catch any AI session that ends a turn asking/waiting" | pass | busy lock no longer lets an asking turn end (away_hook `..._another_process_holds_the_lock`); citations of past decisions not mistaken for asks (`turns_that_only_report_are_let_end`) |

n-a: BASE-5, BASE-6, BASE-7, BASE-8, BASE-11, BASE-12, BASE-13, BASE-20, BASE-21, BASE-22, BASE-23, BASE-25, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-35, BASE-36, BASE-37, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-54, BASE-55, COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-10, COST-11, COST-12, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35 (not exercised: one Rust module fix with unit/integration tests; no dependency, UI, web, remote, security-surface, merge, commit, audit or cleanup work)
n-a: USER-1, USER-2, USER-3, USER-4, USER-5, USER-6, USER-7, USER-8, USER-9, USER-10, USER-11, USER-12, USER-14, USER-15, USER-16, USER-17, USER-18 (keybindings, mockups, ETA, disk cleanup, settings, team-run conduct: not touched by the Stop-hook detector/lock fix)
- fix1: tests written (red run next)
- fix1: red seen (2 FAILED), code changed; running green

## Fix round 1
Findings from review_AW-2.md `## AW-3`, leader decisions D185 (Wait citations) and busy lock with stop_hook_active.

### Changes
- crates/vr-ide/src/ai/away_stop.rs
  - `asking_phrase`: drops empty clauses and passes `last` (the clause is the sentence's last) to `stands`.
  - `stands`: `Stand::Wait if !last && before has a CITES word => false`; in the last clause the old rule stays (end of clause or after a WAITS word).
  - new `CITES` = based, per, following, with, after, as, by, under, given, according. `Stand::Wait` doc updated.
  - `stop_answer`: `Err(Busy) => v["stop_hook_active"].as_bool() != Some(true)`: block (uncounted) only on a first stop; a stop after a block goes through, uncounted, no record. Module doc and `run_stop_hook` doc updated.
- crates/vr-ide/src/ai_away_stop_tests.rs
  - `turns_that_only_report_are_let_end` +3: "Based on your decision, I kept the old API.", "Per your approval, I merged.", "Following your decision, the schema stays."
  - `turns_that_ask_the_user_are_found_in_english` +3: "Ready for your approval.", "Blocked until your decision on X.", "The PR needs your approval before merge." ("I need your decision on the schema before I continue." was already there.)
  - new `the_hook_lets_a_stop_after_a_block_through_when_the_lock_stays_busy` (lock held past LOCK_WAIT, `stop_hook_active: true` → None, stopped/passed (0,0), no stops file; lock free → blocks and counts 1). Helpers `stop_input_with` / `stop_input_after_block`.

### Commands
- Red, after the tests were written and before the code: `run-heavy.sh cargo test -p vr-ide --lib -- away_stop` -> `14 passed; 2 failed`: `turns_that_only_report_are_let_end` (`Based on your decision, I kept the old API.` left: Some(Phrase("your decision"))) and `the_hook_lets_a_stop_after_a_block_through_when_the_lock_stays_busy` (left: Some(block JSON)).
- Green: `run-heavy.sh cargo test -p vr-ide --lib -- away` -> `test result: ok. 58 passed; 0 failed` (run again after rustfmt: 58 passed).
- `run-heavy.sh cargo test -p vr-ide --test away_hook` -> `test result: ok. 5 passed; 0 failed`.
- `cargo fmt -p vr-ide --check` -> fmt_exit=0 (after rustfmt laid out CITES one per line).
- `run-heavy.sh cargo clippy -p vr-ide --all-targets -- -D warnings` -> Finished, clippy_exit=0.
- BLOCKED-STEP: `git checkout crates/vr-ide/src/ai/away_stop.rs` was denied by the guard (BASE-11) after a bad perl edit. I did not restore the file another way: I removed my own broken lines by hand and redid the edit with the Edit tool. The final diff holds only the intended changes (`git diff` checked).

### Rule compliance (fix round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff only away_stop.rs and ai_away_stop_tests.rs, the two findings |
| BASE-2 | pass | D185 CITES rule exactly as decided; Busy rule exactly as decided |
| BASE-3 | pass | +6 detector lines, +1 hook test |
| BASE-4 | pass | red 2 FAILED, then green 58 + 5 |
| BASE-9 | pass | fmt check 0, clippy -D warnings 0 |
| BASE-10 | pass | only `--lib -- away` and `--test away_hook` |
| BASE-14 | pass | long runs in the background; the one sleep loop was denied and dropped |
| BASE-24 | pass | nothing staged (`git status`: 2 files ` M`) |
| BASE-34 | pass | checkout denial honoured, no git workaround |
| COST-9 | pass | nothing left running |
| USER-13 | pass | citation vs wait and the busy-lock choice are both decided in code |
| USER-19 | pass | the last-clause waits still block (4 positives) |
- fix2: blocking tests added, red run

## Fix round 2
Finding from review_AW-2.md `## AW-3 re-check` [major] away_stop.rs:371, D185 amended: the CITES exception applies only when no WAITS word stands before the phrase in the same clause.

### Changes
- crates/vr-ide/src/ai/away_stop.rs: the `Stand::Wait` guard now also needs `!before.iter().any(|w| WAITS.contains(w))`. Docs for `Stand::Wait` and `CITES` updated.
- crates/vr-ide/src/ai_away_stop_tests.rs: two blocking lines added to `turns_that_ask_the_user_are_found_in_english`: "Given that I need your decision, I paused here." and "With the migration pending your approval, I stopped here.". All fix1 negatives kept.

### Commands
- Red: `cargo test -p vr-ide --lib -- away_stop::tests ai_away_stop_tests::turns` -> `2 passed; 1 failed`: `Given that I need your decision, I paused here.` left: None.
- `cargo test -p vr-ide --lib -- away` -> `test result: ok. 58 passed; 0 failed`
- `cargo test -p vr-ide --test away_hook` -> `test result: ok. 5 passed; 0 failed`
- `cargo fmt -p vr-ide --check` -> fmt_exit=0; `cargo clippy -p vr-ide --all-targets -- -D warnings` -> clippy_exit=0
- One lib run passed the 180 s foreground limit and was moved to the background by the harness. I waited for its completion notice and did not poll.

### Rule compliance (fix round 2)
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the guard line, its docs and 2 test lines |
| BASE-2 | pass | D185 amendment as written |
| BASE-3 | pass | +2 blocking detector lines |
| BASE-4 | pass | red 1 FAILED, then green 58 + 5 |
| BASE-9 | pass | fmt 0, clippy 0 |
| BASE-10 | pass | only `--lib -- away`, `--test away_hook` |
| BASE-24 | pass | nothing staged |
| COST-9 | pass | nothing left running |
| USER-13 | pass | decided in code |
| USER-19 | pass | a clause that waits blocks even after a citing word |
