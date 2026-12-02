# FL8: three loaded-run flakes (gate 34) + FL7 reviewer minor

Worktree .claude/worktrees/fl8 (team/fl8 off master 67a877e), target dir target-fl8, logs and `.fixed`
copies in .ai-dev-team/workspace/qa-artifacts/FL8/. Changes unstaged.

## Reproduction
Modules (`ai_tests:: cleanup::tests orch::migrate git_tests`, 208 tests) at `--test-threads=48`: before-1/2/4
passed alone; before-3 (three runs concurrently) reproduced #2. #1 and #3 came out of earlier logs
(FL3/full-1.log, FL4/before-1.log, FL56/before-1.log, A-flake/merge/lib.log carry the #3 signature) and were
reproduced by injecting the load effect (red-1.log).

## Root causes
1. `ai_tests::usage_warning_expires_and_returns_only_for_a_new_window` (PRODUCT defect, small).
   `usage::warn_high` stamped the notice `expires = Instant::now() + 15 s` (real clock) while
   the notice is expired by `background_pass(now)` on the loop's clock, which the test drives with fake
   Instants (`t0 + 17 s`). When the pass at `t0 + 1 s` ran more than ~2 s of real time after `t0` (load),
   the expiry lay beyond `t0 + 17 s` and the warning had not "expired": `the warning expired: ["claude used 90% ..."]`
   (red-1.log reproduces it with a 3 s injected delay). Fix: `warn_high(app, i, now_secs, at: Instant)`;
   `read_usage` passes the pass's own `now`, so the TTL runs on the clock that expires it. Production
   behaviour is unchanged (pass `now` ~ `Instant::now()`).
2. `cleanup::tests::a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s` (test timing
   assumption). Failure (before-3.log): `tests.rs:844 the child is gone`, i.e. the timing assert passed
   and only the instant `/proc/<pid>/stat` check failed. `Supervised::finish` queues SIGKILL to the group after
   the shim leader exits (watchdog.rs:402) and returns; delivery to the shell that ignores TERM is
   asynchronous, so on a loaded machine the shell can still show a live state right after `run` returns. The
   product promise (SIGKILL sent, reaped leader) holds; "dead by now" never did. Fix: poll up to 10 s for
   gone-or-zombie, with the last stat in the message. Still fails if the shell survives. No on-demand red proof
   (needs scheduler lag on the kill); evidence is before-3.log plus the code path.
3. `orch::migrate::tests::migrate_waits_while_a_run_is_active` (test assumption). Failure signature in four
   old logs: `migrate_tests.rs:274 assertion failed: matches!(r.run(false), Outcome::Committed(_))`.
   `flock` belongs to the open file description. A child another test thread forks while `held` is open
   (git/sh spawns in the other tests) keeps a copy until it execs, so `legacy_lock_held` is still true right
   after `drop(held)` and the product correctly answers `RunActive`. Fix: wait (10 s) for the lock to be free
   before the final run, and print the outcome. Red proof: a thread forks a child whose `pre_exec` sleeps
   1.5 s while `held` is open, old assertion: FAILED at the same assertion (red-1.log).
4. FL7 minor `git_tests::git_never_runs_on_the_ui_thread`: the shim slept 30 s and then touched the marker, so a
   run stretched past 30 s could fail with no UI-thread git. The shim now waits for a gate file the test
   creates only after reading the marker (wait capped at 120 s so a stray shim ends), so no worker can touch
   the marker during the ticks however long they take. The marker is read before the gate opens. Red proof
   (gate already open = a git that finishes at once): FAILED "the UI thread waited for a git command to
   finish" (red-1.log).

## Red proofs
All fixed files copied to qa-artifacts/FL8/*.fixed (usage.rs, ai_tests.rs, cleanup_tests.rs, migrate_tests.rs,
git_tests.rs) first. Reverted by Edit (usage.rs TTL back to `Instant::now()` plus a 3 s sleep in the test;
migrate: forked-holder injection and the old assertion; git: gate pre-opened) -> red-1.log: 3 FAILED with the
signatures above. Restored with `cp`, `cmp` identical for all four files (no output). cleanup test: not
red-proofed (see 2).

## Gates
- Modules at `--test-threads=48`, 10 runs (g-1..g-10.log, five at a time concurrently): all exit 0, 208 ok each.
- Full lib once (full-1.log): `2737 passed; 0 failed; 15 ignored`.
- `cargo fmt --all --check`: clean. `cargo clippy --workspace --all-targets -- -D warnings`: clean (clippy.log).
- guards.log (`--test remote_guard --test hook_roots --test no_vr_team`): see report.
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty.

## Files changed
crates/vr-ide/src/ai/usage.rs, crates/vr-ide/src/ai/mod.rs, crates/vr-ide/src/ai_switch_tests.rs (call site),
crates/vr-ide/src/ai_tests.rs (unchanged in the end), crates/vr-ide/src/cleanup/tests.rs,
crates/vr-ide/src/orch/migrate_tests.rs, crates/vr-ide/src/git_tests.rs.

## Reuse
Nothing new to index.

## Rule compliance
No cd, heredoc, pipe (except the grep), cargo fmt write, sed -i, rm, git checkout/restore, real claude, ~/.ssh,
accounts or ~/.claude read. Nothing left running.

## Merge check

Master (DC3) merged into team/fl8. Logs: qa-artifacts/FL8/merge/.

- cargo fmt --all --check: pass
- cargo clippy --workspace --all-targets -- -D warnings: pass
- cargo test -p vr-ide --lib: 2772 passed, 0 failed, 15 ignored
- --test hook_roots: 9 passed; --test no_vr_team: 2 passed; --test remote_guard: 15 passed; 0 failed
- diff grep for `|| true` / `&& false`: no matches
- Flakes (gate 34): none observed; no reruns needed.

Result: MERGE_OK. Nothing left running.
