# FL7: three loaded-run flakes (gate 34), reproduced first

Worktree .claude/worktrees/fl7 (team/fl7 off master 229f21c), target dir target-fl7, logs and copies in
.ai-dev-team/workspace/qa-artifacts/FL7/. Changes unstaged. No product defect found: all fixes are in
tests or in the test-only helper `finish_first` (`#[cfg(test)]`).

## Root causes
1. `ssh_tests::sec_s4_fifty_listed_hosts_run_no_probe`: the 200 ms wall bound is real work on a loaded machine
   (FL56 before-1.log: 815 ms). "No probe" is proved by `f.log() == ""`, not by speed. Fix: the bound is a hang
   detector, `WAIT` (10 s), same as FL56 did for sec_s11.
2. `ai_switch_tests::closing_a_team_tab_during_its_busy_retry_starts_nothing` (`ensure_tries()` None, want
   Some(1)): the FL56 guess (50 ms lock seam elapsing) is wrong: the seam only makes the check answer Busy
   (which it does either way). Real cause: `team_start::finish_first` (cfg(test)) waited
   `recv_timeout(10 s)` for the first check's answer; the check runs a git clone, which exceeds 10 s under the
   130-thread load (FL56 g-1.log: the sibling test timed out waiting for the same check at the same time).
   A timeout maps to `got = None` -> `err_failed`, `busy = false`, so `ensured` ends the switch
   (`pending` None) and `ensure_tries()` is None. Proof: red-1.log, with the timeout set to 1 ms the test fails
   with exactly the original signature (`left: None, right: Some(1)` at ai_switch_tests.rs:3772). Fix:
   `finish_first` waits 120 s. The timeout is the only change; it can not hide a hang beyond 120 s.
   (First hypothesis tried and rejected: the loop absorbing the first answer in `until`; a 300 ms injected
   delay left the test green, `background_pass` does not poll the checks.)
3. `git_tests::git_never_runs_on_the_ui_thread` (1.79 s): not a product defect. The shim git sleeps 2 s per
   command, so a git call on the UI thread would take >= 2 s per call; 1.79 s is below one call, i.e. the
   20 ticks + draws were stretched by scheduling, not by waiting for git. My 5 s bound with a 10 s sleep also
   failed at 6.04 s in a doubled 48-thread run, so any wall bound is unsound. Fix: measure what the name claims.
   The shim sleeps 30 s, then touches a marker, then runs git; a git call on the UI thread would have to
   finish before its tick returned, so the assertion is "no marker after 20 ticks + draws". No wall clock.
   `slow_git` became unused and was removed (clippy dead_code).

## Extra fixes found by my module runs (same module, same class as FL56 item 1)
- `ai_switch_tests::three_switches_in_thirty_minutes_then_notice_only` (m26-7.log: `timed out: switch ... seen
  [false]`): the limit event raised only after a quiet second as a late pass saw it; `switched` -> `switched_late`
  (FL56's `until_ticking`) for the two `limit` + `switched` pairs.
- `ai_switch_tests::a_limit_during_the_back_off_is_kept_and_written_after` (f-10.log, line 2944
  `busy_until.is_some()`): same race; the state lock is now held until `until_ticking` saw the back-off start,
  then dropped.
  Neither of these two has an on-demand red proof (needs a specific interleaving); evidence is the failing logs.

## Red proofs (copies in qa-artifacts/FL7/*.fixed, restored with cp, cmp identical)
- red-1.log: ssh bound back to 200 ms with an injected 300 ms scheduling delay: FAILED; git old shim + old
  1500 ms bound with an injected 1.8 s delay: FAILED (2.07 s); team_start recv_timeout 1 ms: FAILED with the
  original None/Some(1) signature.
- red-2.log: new git test with the shim not sleeping (a git that finishes at once) and 1.5 s wait: FAILED
  "the UI thread waited for a git command to finish". Restored, cmp identical.

## Gates
- Modules ai_switch_tests, git_tests, ssh_tests, ssh::tests (remote_git_tests skipped), `--test-threads=26`
  as FL56: g-1..g-10.log on the final test code, 10/10 ok. Earlier series (m26-1..7, f-1..10) found the two
  extra flakes above and were restarted.
  At `--test-threads=48` the whole git_tests module fails by itself (8-12 "timed out waiting for gutter marks"
  etc.) with my git test skipped too (ctl-1.log), so that is machine load, not this change.
- Full lib once (full-1.log): `2737 passed; 0 failed; 15 ignored` (before the last edit, which only removed the
  unused `slow_git` and was followed by clippy and a rerun of the five touched tests, final-named.log, 5 ok).
  Gate 34 classification: no failures.
- `cargo fmt --all --check`: clean. `cargo clippy --workspace --all-targets -- -D warnings`: clean (clippy.log;
  the first run flagged `slow_git` unused, removed).
- `--test remote_guard --test hook_roots --test no_vr_team`: guards.log, exit 0.
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty; control grep (`UI_SLEEP\|sleep 30`) on the same diff
  matches, so the pipe half works.

## Files changed
crates/vr-ide/src/ssh_tests.rs, crates/vr-ide/src/git_tests.rs, crates/vr-ide/src/ai_switch_tests.rs,
crates/vr-ide/src/ai/team_start.rs (cfg(test) helper only).

## Reuse
`Env::until_ticking`, `Env::switched_late`, `shim_git`, `WAIT` reused. Nothing new to index.

## Rule compliance
No cd, heredoc, pipe (except the grep), cargo fmt write, sed -i, rm, git checkout/restore, real claude, ~/.ssh,
accounts or ~/.claude read. Nothing left running.
