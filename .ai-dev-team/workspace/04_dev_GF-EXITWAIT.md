# GF-EXITWAIT notes

## Root cause
Test `event_loop::tests::exit_restores_and_writes_recovery_before_waiting_for_a_replace` (event_loop.rs ~490) asserted `took < 2 s` for the whole `exit_with`. That sequence, after restore and recovery, also runs `close_recent_files(500 ms)`, terminal/remote/git shutdown and the 500 ms replace wait, so under machine load (71 s suite) it took 3.18 s. Not a product slow path: `exit_with` restores the terminal and calls `finish` (recovery) first, before any of these waits (event_loop.rs `exit_with`, lines ~148-155); the test's restore/recovery timestamps passed.

## Change
Test only, crates/vr-ide/src/event_loop.rs: removed the 2 s upper bound (the exit returning proves the wait is bounded) and replaced the absolute 200 ms bounds with ordering checks relative to the total: `restored + wait <= took` and `recovery_mtime_offset + wait <= took + 50 ms`. If restore or recovery happened after the wait started, these fail regardless of load; `took >= wait` still proves the wait ran.

## Fix round 1
Review major: the bounded-wait check was gone. Restored it as `took >= wait && took < wait + 30 s` (known work after recovery is about 1 s, load outlier 3.18 s, so load-tolerant but an ignored bound or extra wait is caught). Ordering checks kept.

## Gate command
`cargo test -p vr-ide --lib event_loop::tests::exit_restores_and_writes_recovery_before_waiting_for_a_replace` (not run here: project rule forbids cargo until the batch; rustfmt --check clean).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no git checkout/restore/stash/switch used |
| BASE-38 | pass | rustfmt --check on event_loop.rs only, clean |
| BASE-54 | n-a | no scratch output produced |
| COST-5 | pass | nothing left running |
