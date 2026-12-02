# FL9 notes

- Task: two DC3 cleanup tests flake under load. Test code only.
- docker.rs `a_process_left_holding_the_output_pipe_does_not_hold_the_scan`: bound was TERM_GRACE+4 s (7 s); now `< 20 s` (holder lingers 30 s).
- tests.rs `a_child_past_the_deadline_gets_term_then_kill_and_is_reaped_within_3_s`: upper bound 300 ms + TERM_GRACE + 500 ms replaced by + 10 s hang detector; added lower bound `took >= TERM_GRACE` (child ignores TERM, so only the KILL ends it).
- Real cause of the docker flake (test fixture race, not production): the fake docker started the holder as `setsid sleep &` and exited at once; under load the holder was still in the fake's process group and died with the group SIGKILL on exit, freeing the pipe, so the scan listed Items instead of "stayed open". The fake now starts the holder with `/bin/sh -c 'echo $$ > linger.pid; exec sleep'` under setsid and waits (polling with the PATH-limited tools: sleep, `[`) until the pid file exists, i.e. the holder left the group. (PATH of the fake has only env readlink awk cat sleep printf setsid; no rm/mv/mkfifo/sh.)
- Proofs (logs in qa-artifacts/FL9/): both tests pass (two.log); `-p vr-ide --lib cleanup` 175 passed in 3 consecutive runs under machine load (cleanup4/5/6.log); before the fixture fix the same run failed 4 times in a row.
- Red: mod.rs collect grace TERM_GRACE -> 60 s: docker test FAILED at took bound (30.9 s, red2.log); prio.rs KILL after Duration::ZERO instead of TERM_GRACE: deadline test FAILED "ended 372ms after start, before the KILL" (red.log). Both files restored, cmp empty, git status shows only the two test files.
- Gate: fmt --check ok, clippy --workspace --all-targets -D warnings ok, guards hook_roots/no_vr_team/remote_guard ok (9, 2, 15 passed), grep `|| true`/`&& false` in diff empty.
