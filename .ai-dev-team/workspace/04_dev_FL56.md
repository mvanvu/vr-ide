# FL56: FL5 + FL6 loaded-run flakes (reproduced first)

Worktree .claude/worktrees/fl56 (team/fl56 off master c0191a8), target dir target-fl56, logs in
.ai-dev-team/workspace/qa-artifacts/FL56/. Tests only; no product code changed (see "Product?").

## Progress
- Read FL3/FL4 notes and all seven tests with their helpers.
- Baseline: full lib at --test-threads=48 (before-1.log, 81 failed of 2685, machine shared with other
  agents). Of the set, 3 failed there: blame cap, remote_lifecycle disconnect, ssh s11.
  watchdog and dialog failures taken from earlier logs (R1/merge2/lib.log, S10a/merge/lib.log);
  no_session_id from FL4's before-1.log.
- Fixed each; after-1.log (48 threads): all six of the set pass (watchdog, dialog, ssh, blame, lifecycle,
  no_session_id), 77 failed elsewhere (unrelated, other load-sensitive tests).
- Red proofs, module runs, full lib x2, fmt, clippy, guards: below.

## Root cause per test
1. FL5 `ai_switch_tests::no_session_id_switches_to_a_new_conversation` (not reproduced in my baseline;
   evidence FL4 before-1.log "timed out in until"). `Env::limit` does `step(0); step(1100)` once. The
   limit event is raised by a loop pass that sees the limit line quiet for a second on the loop's virtual
   clock; a pass that saw the output late (loaded) leaves no event, and `Env::switched` then passes at a
   frozen clock until the 10 s WAIT. Same race FL4 fixed for the continue prompt. Fix:
   `Env::until_ticking` / `Env::switched_late` (the FL4 idea): pass while waiting and move the loop
   clock 1100 ms after 100 ms real of no change, at most twice. First attempt made it the default for
   `switched` with up to 5 moves; that broke `the_old_run_ends_before_the_new_one_starts` (the clock
   moves counted against the old run's 5 s end deadline, so it was killed and "end work" never
   logged). So: a separate method, 2 moves, used only by this test.
2. FL6 `blame_column_tests::a_file_over_the_cap_says_too_large_once` (reproduced, before-1.log:
   `["Blame annotations on"]`, 0 != 1). The "too large" notice is raised after the folder's async git
   discovery answered; the test ticked 20 x 5 ms (100 ms real). Fix: wait (deadline-based, 15 s via
   `git_tests::wait`) for the notice, then keep the 100 ms of ticks to prove it comes once.
3. FL6 `orch::watchdog::tests::stall_tick_kills_only_the_silent_child_and_leaves_others` (R1/merge2
   lib.log: `assertion failed: dog.tick(t0).is_empty()`). The child's stall clock starts at its real
   spawn; `t0 = Instant::now()` was taken after spawning three processes, so under load more than
   100 ms had passed and the first tick already stalled the child. The product's `tick(now)` is the
   seam (a virtual clock, saturating). Fix: first tick at `before`, an Instant taken before the spawns
   (no silence by construction); later ticks at `t0 + 150 ms` where `t0` is after the spawns (always
   >= 100 ms past the silent child's last output, < 10 s for the busy one). Fully deterministic.
4. FL6 `remote_lifecycle_tests::remote_lifecycle_disconnect_ends_terminals_helper_and_master_and_goes_local`
   (reproduced, before-1.log: `Connected != Closed`, "the helper was told to end"). `disconnect` bounds
   the helper's Shutdown by `CLOSE_WAIT` (2 s, by design: a hung helper must not hold the window) and
   goes on; the helper's kill ladder for a shell still starting under load takes 1-2.5 s plus, so
   `remote.state()` can still be Connected right after. Fix mirrors team/ssh-ws S10a (same text, so the
   merge is clean): wait for the shell to answer a typed line before disconnecting, and wait (10 s
   deadline) for `Closed` before asserting. The integration branch has its own version of this test (its
   /proc loop was also refactored into `wait_no_process_in`); keep theirs on merge. Master's product
   bound is unchanged.
5. FL6 `dialog_tests::save_as_to_own_path_never_loses_a_concurrent_write` (R1/merge2 and S10a/merge
   lib.logs: "a refused write asks again; dialog: None; notices: Save: a.txt: the file changed again
   while it was being restored ...; the other version was kept at ...vr-ide-conflict-..."). A writer
   landing inside the restore step of `safe_replace` (`Outcome::Kept`) makes the save end with the
   error notice naming the conflict copy, not the prompt again (`save_doc` has no prompt path for
   a kept copy; `keep_mine` has). No version is lost (the test's own `assert_no_lost_write_swapping`
   counts the copy as kept) and the user is told where it is. Not reproduced in my baseline; the
   rate is the writer's timing against the restore step, which load widens. Fix: the refusal
   check accepts either the prompt again or (a conflict copy exists and the notice says "kept at").
   Both outcomes were already allowed by the no-loss assertion; only the UI-expectation was too narrow.
6. FL6 `ssh::tests::sec_s11_hostile_configs_neither_hang_nor_flood` (reproduced: 756 ms vs 200 ms bound).
   The test reads 5,000 lines plus a 1 MiB capped file and hostile paths; the bound is a hang
   detector, but 200 ms is real work on a loaded machine. Fix: 5 s (`HOSTILE_BOUND`), both places; a
   read that waits on the FIFO or /dev/zero never ends, and the content asserts (alias cap, "ok"
   first) are kept. Sibling `ssh_tests::sec_s4_fifty_listed_hosts_run_no_probe` (200 ms, failed 815 ms
   in before-1.log) has the same flaw; not in the brief, left.

## Fixes beyond the list (found by my own module runs; same module, same class)
- `blame_column_tests::a_slow_blame_of_another_tab_never_holds_back_this_one`: bound 5 s -> 20 s (the
  other tab's blame sleeps 30 s, so a real wait still fails it).
- `remote_lifecycle_tests::remote_lifecycle_drop_and_reconnect_tell_once_and_recheck_changed_files`
  and `..._one_supervisor_drop_then_reconnect_leaves_one_current_notice`: state reaches the window
  before the "lost" notice event; settle now waits for both.
- `ai_switch_tests::closing_a_team_tab_while_its_switch_check_waits_starts_nothing` and
  `closing_a_team_tab_during_its_busy_retry_starts_nothing`: the answer waits used 10 s while the
  check runs git clone (FL4's CHECK_WAIT = 60 s); now `until_within(CHECK_WAIT, ...)`.
- Seen once and NOT fixed: `closing_a_team_tab_during_its_busy_retry_starts_nothing` at
  ai_switch_tests.rs:3770 (`ensure_tries() == None`, expected Some(1)) in g-1.log under 5 concurrent
  26-thread runs (130 threads); likely the 50 ms cleanup-lock seam elapsing before the check asked.
  Needs its own look.

## Product?
No product bound or race found. `CLOSE_WAIT` 2 s and `SHUTDOWN_DEADLINE` 10 s are a deliberate design (the
window never waits on a hung helper); `Watchdog::tick(now)` is already a virtual clock; the `Kept`
outcome is the protocol's documented result.

## Failure rates (--test-threads=48, full lib, machine shared with other agents)
- Before (HEAD, before-1.log): 81 failed; of the six reproducible-by-name in my set: blame cap, lifecycle
  disconnect and ssh s11 failed (3 of 3 reproduced); the others from earlier logs.
- After (after-1.log): 0 of the set failed (77 other failures, all other load-sensitive tests).
- Red proof (mutated-1.log, fixes for blame cap, watchdog, lifecycle disconnect and ssh s11 reverted by
  Edit, others unchanged): all four FAILED. Files copied to qa-artifacts/FL56/*.rs.fixed first, then
  `cp` back and `cmp` identical for the four files (and dialog, ai_switch). Not red-proofed: no_session_id
  and dialog (not reproducible on demand here; their races need a specific interleaving). Later edits
  to blame/lifecycle/ai_switch_tests files (extra waits above) happened after the .fixed copies.

## Gates
- Modules (ai_switch_tests, blame_column_tests, orch::watchdog, remote_lifecycle_tests, dialog_tests,
  ssh::tests in one invocation, --test-threads=26) on the final code: h-1..h-10.log, 10/10 ok
  (202 passed each). Earlier rounds (mod-*, fmod-*, g-*) failed in the extra tests listed above and were
  fixed; run 3-5 at a time.
- Full lib default twice (full-1.log, full-2.log): NOT clean, because other agents load the machine
  (924 s and 631 s): full-1 6 failed (remote_ai_*, ai_team_tests enter_restart..., cleanup deadline,
  git_never_runs_on_the_ui_thread, heavy wall_limit, syntax), full-2 1 failed
  (git_never_runs_on_the_ui_thread). None in my set or my touched modules; all are in the
  before-1.log list or other load flakes outside this task.
- `cargo fmt --all --check`: clean. `cargo clippy --workspace --all-targets -- -D warnings`: clean
  (clippy.log).
- `git diff -U0 | grep -nE '\|\| true|&& false'`: empty; control grep for `HOSTILE_BOUND: Duration` on
  the same diff matches, so the pipe half works.
- guards: see guards.log.

## Reuse
`git_tests::wait`, `Env::until_within`, `CHECK_WAIT`, `wait_text`, `type_line` reused. New:
`Env::until_ticking`, `Env::switched_late`, `HOSTILE_BOUND`.

## Rule compliance
Tests-only change. No cd/heredoc/pipe except the grep, no cargo fmt writes, no rm, no git checkout/
restore. Nothing left running except possibly the guards run noted in the report.
