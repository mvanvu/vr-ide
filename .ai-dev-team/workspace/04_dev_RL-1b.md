# RL-1b — the orchestrator lock is free before a reload starts the new vr-ide

## Problem
Post-merge full run: `reload_finish_drops_the_app_before_the_launcher_and_names_the_way_back`
saw the orchestrator lock still held when the launcher ran (passes alone). `release()` only
closed the lock's fd; a child another thread forked meanwhile shares that open file until it
execs, so the flock outlived the drop — the new vr-ide could start as a viewer.

## Fix
- `orch/store.rs` `OrchestratorLock::release`: `flock(Unlock)` before the close (as
  `session.rs` `unlock` already does for the session lock).
- `reload::finish`: notes the repo whose lock this window holds, drops the App, then
  `wait_lock_free(repo, LOCK_WAIT = 5 s)` polls `OrchestratorLock::try_acquire` (released at
  once) every 20 ms; not free by the deadline → a line on stderr (the window log) and the start
  goes on.

## Reuse

| Need | Existing code reused |
|---|---|
| Lock probe | `OrchestratorLock::try_acquire` / `release` |
| Repo held | `Orchestrator::repo`, `Orchestrator::lock` |

## Tests
- New `reload_waits_for_the_orchestrator_lock_to_come_free`: held → false after the bounded
  wait (not skipped), released → true.
- `reload_finish_drops_the_app_before_the_launcher_and_names_the_way_back` now deterministic.

## Verify
- `cargo test -p vr-ide --lib reload` 5× into target-rl1b: 47 passed each time.
- fmt --check clean; clippy `-D warnings` clean; `cargo clean` of target-rl1b done.
- Red proof is not separate: the failing post-merge run (`lock_free = [false]`) is the red.
