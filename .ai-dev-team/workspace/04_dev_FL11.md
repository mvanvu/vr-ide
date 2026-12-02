# FL11 notes: host-dependent tests

Worktree .claude/worktrees/fl11 (branch team/fl11). Test-only; no product change.

- remote_ai_tests: child PATH was `fakebin:/usr/bin:/bin`; host has /usr/bin/codex. Child PATH is now `fakebin:sysbin`, sysbin = symlinks of /usr/bin and /bin minus claude/codex/gemini. Reproduced on master first (5 failed). Now 0 failed.
- cleanup/tests.rs procscan test: asserts about the test's own child (no unread reason for /proc/<pid>/, its cwd path and comm seen); `uses`/`runs` asserts kept when the scan is complete, fail-closed (`uses` true) asserted when not. Product untouched.
- remote_file_tests: snapshot differed because the dialog wraps by the real host name length (machine hostname, 14 chars; blessed one was 31). Test now sets the server host to a fixed 31-char name (window_on_host); snapshot unchanged. Product output not wrong.
- recovery.rs tests: the panic hook is process-wide, so panics of other test threads were counted/kept. Previous hook now records messages; tests look at their own markers only; the bounded test is exact when no foreign panic is seen, else checks len, tail form and count >= 5.
- Docker pipe flake: not reproduced, untouched.
- Skipped: reading project-profile guard command (denied, USER-17), so the guard was not run.

Runs: targeted set (remote_ai_tests, link prompt, procscan_sees, recovery::tests) 44 passed x3. Full lib: 2859 passed, 4 failed, all outside the task set and flaky: ai::accounts::login_tests::remove_is_refused_while_the_login_window_is_open and 3 remote_terminal_tests (host login shell prints ssh-agent output; a rerun of that module failed 3 different tests, then passed).

## Continuation (second agent)
- remote_terminal_tests x3: `in_clean_home` re-runs the test as a child process with HOME = empty tempdir (VR_RT_CLEAN_HOME marker), so the host ~/.profile/.bashrc (ssh-agent) never runs; product unchanged, assertions unchanged. Module 27 passed x3.
- login_tests::remove_is_refused_while_the_login_window_is_open: passed alone; failed in the full run at the last `remove` ("its login window is open") after `drop(window)`. Cause: a fork in another test thread holds a copy of the flock descriptor until its exec closes it, so the lock outlives drop under load. Test now retries only that exact refusal for up to 10 s after drop; every refusal assertion before it is untouched. login_tests 4 passed x3.
- recovery.rs: fixed a stray typo in line 1 of the module doc ("odified" -> "modified") left by the earlier edit.
- recovery bounded test, what each branch catches: len == MAX_DEFERRED+1 (always) catches a broken cap or lost summary entry; tail must parse as "and N more worker panics" (always) catches a changed or missing overflow summary; N >= 5 (always) catches overflow panics not being counted; when no foreign panic is seen and N == 5, kept[0] contains "again 0" catches a wrong keep order (first kept, not last). Fallback (foreign panics present) still catches a broken bound, tail form and count; only the exact order/count check is skipped.
- Guard (fmt --check + clippy --workspace --all-targets -D warnings) via run-heavy: Finished, 0 warnings (qa-artifacts/FL11/guard.log).
- Full `cargo test -p vr-ide --lib` via run-heavy: 2863 passed; 0 failed; 15 ignored (qa-artifacts/FL11/full2.log). Docker pipe test did not flake, no rerun needed.
- Nothing left running.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-10 | pass | only related tests per module plus the full lib once |
| BASE-14 | pass | guard and full lib ran as background tasks, no sleep loops |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | guard run unnarrowed, guard.log |
| BASE-38 | pass | rustfmt --edition 2024 only on the two changed files |
| COST-9 | pass | no server, watcher or browser left running |
| COST-15 | pass | no snapshots regenerated |
n-a: BASE-1, BASE-2, BASE-3, BASE-4, BASE-5, BASE-6, BASE-7, BASE-8, BASE-9, BASE-11, BASE-12, BASE-13, BASE-15, BASE-16, BASE-17, BASE-18, BASE-19, BASE-20, BASE-21, BASE-22, BASE-23, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-51, BASE-52, BASE-53, BASE-54, BASE-55
n-a: COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-8, COST-10, COST-11, COST-12, COST-13, COST-14, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35
n-a: USER-1, USER-2, USER-3, USER-4, USER-5, USER-6, USER-7, USER-8, USER-9, USER-10, USER-11, USER-12, USER-13, USER-14, USER-15, USER-16, USER-17, USER-18, USER-19
