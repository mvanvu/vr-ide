# FR-SUP A halted reconnect supervisor writes no link state

Mode: bug (implement), side be. Task base 4eea36725e8840410d37c235ce5b1a44dd78430a, tree at cf5348bf.

- Files changed: `crates/vr-remote/src/supervisor.rs` (product: `Worker::run`, new `Worker::show`, `Worker::cycle`; test module: 3 tests + local doubles). Nothing else.
- Tests added (in `crates/vr-remote/src/supervisor.rs` `mod tests`):
  - `supervisor_halted_before_its_thread_runs_writes_no_state`
  - `supervisor_halted_during_a_try_writes_no_later_state` (tries 1..=3 x passing / lasting launch error)
  - `supervisor_started_after_a_halted_one_still_sees_the_drop`
- Deviations from the plan: none. The halt-during-a-try writes (`Reconnecting{n+1}`, `Failed(reason)`, `Failed(GaveUp)`) are the same defect as the board row's ("cycle writes before it checks `ended()`") and are guarded by the same helper.
- Out-of-scope issues noticed: `not mine: crates/vr-ide/src/ssh_conn/attempt_tests.rs — typed_secret_is_stored_only_after_the_login_succeeded: assertion failed: w.store.holds(&id, SecretKind::Password)` (line 1155). It failed once in the related `ssh_conn` run and passed when rerun alone. Likely cause, not changed: `MemoryStore::set` (`crates/vr-ide/src/ssh_conn/secret_store.rs:1115-1119`) records the `Set` call in `begin` under one lock and inserts the value under a second lock. The test waits for `sets == 1` on another thread and then reads `holds`, which can land between the two. A test-double fix (record and insert under one lock) belongs to its own task.

## Progress
- Read `supervisor.rs`, the `tests/reconnect.rs` helpers, `tests/common/mod.rs` (`NoWait`), `remote.rs` (`set_state`: `Closed` is final, events go out synchronously), and the FR-CI2 notes and mutation.
- Red: wrote the 3 tests and ran them on the unfixed code, which gave 3 failures for the expected reasons (below).
- Green: guard in `run`, plus `show` before every state write in `cycle`.
- Mutations: each of the two `Failed` guards undone on its own made the during-a-try test red at the expected sub-case (below). The file was restored and `cmp` reported it equal.
- Related set: vr-remote all green, clippy clean, vr-ide `ssh_conn` 360/1 with one unrelated flake (see above). fmt run on the changed file.

## Cause
`Worker::run` started with `if self.remote.state() == LinkState::Stalled { self.cycle(); }` and never looked at the stop. `cycle` then wrote `Reconnecting { n }` before it checked `ended()`. A supervisor halted before its thread was scheduled (`Supervisor::drop` / `halt` does not join) therefore still wrote `Reconnecting { n: 1 }` once. The same applied inside a cycle: when a launch returned a non-`Cancelled` error while the halt happened, the next try's `Reconnecting { n+1 }`, the `Failed(reason)` of a lasting error, or the `Failed(GaveUp)` after the last try was still written by a halted supervisor.
Effects: a place closed during a drop could show "reconnecting" once. In the FR-CI2 interleaving, a new supervisor on the same link then saw `Reconnecting`, not `Stalled`, and treated its drop as stale, so the link stayed `Reconnecting { n: 1 }` for good.

## Fix
- `Worker::run`: `if !self.ended() && self.remote.state() == LinkState::Stalled { self.cycle(); }`.
- `Worker::show(s) -> bool`: writes the state only when `!self.ended()`. `cycle` routes all three writes through it: `Reconnecting { n }` at the top of each try (and returns when it was not written), `Failed(reason)` and `Failed(GaveUp)`.
- Concurrency: `ended()` takes the stop's mutex and then, separately, the link mutex. Neither is held while the other is taken, and `set_state` takes the link mutex after both were released. So there is no new lock order, and the halt path (`Stop::set` + `Msg::Stop`) is unchanged and does not block.
- Residual: a halt that lands between `ended()` and `set_state` inside one step can still let that one write through. Closing it would need the write made under the stop lock, a new lock order the brief rules out. `Closed` stays final in `Remote::set_state`, so a closed place is never reopened by that write.

## Red / green proof (BASE-3, BASE-51)
Deterministic seam: the tests run `Worker::run`, the body of the supervisor's thread, on the test thread with the stop set before it starts. That is "halted before its thread is scheduled" made certain, with no sleep. The halt during a try comes from a connector whose launch sets the stop it is given. The third test starts a real `Supervisor` after the halted worker ran, which is the losing FR-CI2 interleaving.

Red (unfixed code):
```
test supervisor::tests::supervisor_halted_before_its_thread_runs_writes_no_state ... FAILED
  left: [Reconnecting { n: 1 }]
 right: []
test supervisor::tests::supervisor_halted_during_a_try_writes_no_later_state ... FAILED
assertion `left == right` failed: halted at try 1 by Timeout(Starting)
  left: [Reconnecting { n: 1 }, Reconnecting { n: 2 }]
 right: [Reconnecting { n: 1 }]
test supervisor::tests::supervisor_started_after_a_halted_one_still_sees_the_drop ... FAILED
no Failed(GaveUp) in time; got [Reconnecting { n: 1 }]
test result: FAILED. 5 passed; 3 failed; ... 104 filtered out; finished in 20.01s
```
Per-guard mutations on the fixed file (copied to `qa-artifacts/FR-SUP/supervisor.rs.fixed` first, restored with `cp`, `cmp` equal):
```
== mutation 1: GaveUp write unguarded
assertion `left == right` failed: halted at try 3 by Timeout(Starting)
  left: [Reconnecting { n: 1 }, Reconnecting { n: 2 }, Reconnecting { n: 3 }, Failed(GaveUp)]
== mutation 2: Failed(reason) write unguarded
assertion `left == right` failed: halted at try 1 by NoHasher
  left: [Reconnecting { n: 1 }, Failed(Connect(NoHasher))]
restored-equal
```

## Final runs
```
cargo fmt -- crates/vr-remote/src/supervisor.rs
run-heavy.sh cargo test -p vr-remote --locked                       exit 0
  unittests src/lib.rs   test result: ok. 112 passed; 0 failed   (3 new supervisor tests ok)
  tests/reconnect.rs     test result: ok. 26 passed; 0 failed
  tests/e2e_drop.rs 9/0, e2e_install 9/0, e2e_sshd 1/0, fetch 21/0, fs_conformance 57/0,
  master 45/0, pty 22/0, search 18/0, testkit 6/0 (git, install, session: all ok)
run-heavy.sh cargo test -p vr-ide --lib ssh_conn --locked            exit 101
  test result: FAILED. 360 passed; 1 failed; 2 ignored
  failed: ssh_conn::attempt::tests::typed_secret_is_stored_only_after_the_login_succeeded
  rerun alone: test result: ok. 1 passed; 0 failed   -> not mine (see above)
run-heavy.sh cargo clippy -p vr-remote --all-targets --locked -- -D warnings
  Finished `dev` profile [unoptimized + debuginfo] target(s) in 13.09s
```
Logs: `qa-artifacts/FR-SUP/vr-remote.log`, `vr-ide.log`, `clippy.log`. The build folder `qa-artifacts/FR-SUP/target` is NOT removed: `rm -rf` on it was denied by the permission check and not routed around (BASE-34); the leader removes it. Nothing is left running.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| A clock that never waits | `tests/common/mod.rs` `NoWait`, `tests/reconnect.rs` `FakeClock` | same 3-line double redefined in the unit module: integration-test helpers cannot be imported into the lib's `#[cfg(test)]` module |
| A connector with scripted launches | `tests/reconnect.rs` `TestConnector` | not reusable from the unit module (integration test crate); a minimal `Scripted` instead, which also sets the stop it is given |
| A connected link that drops | `crate::testkit::remote` + `ServerHandle::kill` (used by `fs.rs` unit tests) | reused |
| Waiting for a state | `tests/reconnect.rs` `until` | same shape (`until_state`, event-driven, 20 s bound, panics with what came) |
| Running the worker deterministically | `Supervisor::start` | `Worker::run` called directly: the thread body, no hook added to product code |

Nothing new for `capabilities.md`: the doubles are private to the test module.

## Failure cases
- Halted worker writes state, halt before the thread runs (brief): test `crates/vr-remote/src/supervisor.rs::tests::supervisor_halted_before_its_thread_runs_writes_no_state`.
- Halted worker writes state, halt during a try (`Reconnecting{n+1}`, `Failed(reason)`, `Failed(GaveUp)`): test `...::supervisor_halted_during_a_try_writes_no_later_state`.
- Stale-drop detection in a new supervisor (brief; the FR-CI2 interleaving): test `...::supervisor_started_after_a_halted_one_still_sees_the_drop`.
- A halt racing the check-then-write inside one step: n-a as a test. It needs the write under the stop lock, a new lock order the brief forbids; see Residual.
- A halted worker blocked forever / halt path blocking: n-a. The halt path is unchanged; the fix only adds reads of the stop before writes.

## Self-review
- No assertion, timeout or wait in existing tests changed. The existing reconnect suite (26) and e2e_drop (9) stay green, so a live supervisor's states are unchanged.
- `show` returns `false` only when ended. The `return` that follows equals the old post-wait `ended()` return, so cycle control flow for a live supervisor is unchanged.
- The tests use no sleep as an oracle: run is synchronous, and the only wait is event-driven with a 20 s upper bound.
- Comments say what the code does.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | 3 tests red on unfixed code for the expected reasons, green after; each `Failed` guard proven by its own mutation; deterministic (synchronous `Worker::run`, event wait) |
| BASE-16 | pass | Reuse table: testkit link reused; integration doubles cannot be imported into the unit module, minimal equivalents mirror them |
| BASE-11 | pass | no checkout/restore/stash/reset; mutation undone from a copy |
| COST-26 | pass | only the brief's related commands, heavy ones through run-heavy.sh; one unrelated failure rerun alone once and reported as not mine |
| BASE-51 | pass | `supervisor.rs.fixed` copy before the mutations, restored with cp, cmp equal |
| BASE-54 | pass | CARGO_TARGET_DIR under qa-artifacts/FR-SUP only; its removal was denied by the permission check, left for the leader |
| BASE-38 | pass | cargo fmt only on crates/vr-remote/src/supervisor.rs |
| BASE-34 | pass | no denied step; no faked User-Agent |
| BASE-14 | pass | long runs as background tasks, read once on completion; no polling |
| BASE-24 | pass | nothing staged or committed |
| COST-5 | pass | nothing left running |
| COST-8 | pass | Edit tool for code; perl -pi only for the temporary mutations |
| BASE-6 | pass | comments describe behaviour, not history |
| BASE-19 | pass | notes created before the first change, progress per step |
| COST-31 | pass | `## Failure cases` above, brief's two items mapped to tests |
| BASE-56 | pass | only the guards the row asks for; no new API, no hook in product code |
| BASE-25 | n-a | no guard command named for this task |

DONE FR-SUP
