# FR-CI2 Fix the CI-only flake of a_retry_that_rebuilds_the_link_empties_the_old_restarts_cell

Mode: bug (implement), side be. Task base 9a96ebe84b444925cf401523f65fb7c3435dd990, tree at ae29488d.

- Files changed (test files only, no product code):
  - `crates/vr-ide/src/ssh_conn/lifecycle_tests.rs` (`ends_with`: +6)
  - `crates/vr-ide/src/ssh_conn/flow_tab_tests.rs` (two supervisor swaps: +5 each)
  - `crates/vr-ide/src/ssh_conn/flow_err_tests.rs` (`World::gate_reconnects`: +5)
- Tests added: none; the fix is in the test harness of the existing tests. The red proof is a forced-interleaving mutation (below).
- Deviations from the plan: the scope grew from `lifecycle_tests.rs` to the two `flow_*_tests.rs` files under the leader's scope addition ("fix every failure that shares a cause"); they fail the same way under the forced interleaving.
- Out-of-scope issues noticed: see "Latent product edge" below (not changed).

## Progress
- Read the CI log of job 152112452788 (saved: `.ai-dev-team/workspace/qa-artifacts/FR-CI2/ci.log`): ubuntu-24.04, vr-ide lib binary `vr_ide-5208474a92104c84`, 2199 tests in 68.66 s; the test failed at 23:28:08 after `World::until`'s 10 s in `ends_with` (lifecycle_tests.rs:1772 → 492). No real ssh, no sleep and no other test involved; the link state simply never became Failed.
- Read the test, `World::until`, `ends_with`, `registry.rs` (the place's life with the connect's supervisor is built by `life_of` right before `ConnState::Connected`), `remote/lifecycle.rs` (`life_with`), `vr-remote/src/supervisor.rs`.
- Root cause found; test-side fix in `ends_with`.
- A load loop (40 runs on 1 CPU with 3 busy loops, `qa-artifacts/FR-CI2/loop.sh`) was started on the unfixed code and stopped on the leader's priority change (full CI-like run first); no result recorded from it. The red proof is the deterministic mutation instead.
- Full CI-like run, `--no-fail-fast`: 0 failures (below).
- Deterministic red/green with a forced interleaving (below); it also found 3 tests in `flow_tab_tests.rs` / `flow_err_tests.rs` with the same cause; fixed the same way.
- Final: fmt on the 3 files, vr-ide lib 2187/0, clippy clean. Build folders removed.

## Cause
`ends_with` gives the place a second reconnect supervisor (`LaunchFails`) by replacing `live.life`. The connect's own supervisor (FakeConn) is only dropped, which halts it without waiting (`Supervisor::drop` → `halt`). Then the helper is killed (link → `Stalled`).

`vr-remote/src/supervisor.rs` `Worker::run` starts with `if self.remote.state() == LinkState::Stalled { self.cycle(); }` without looking at the stop, and `cycle` writes `Reconnecting { n: 1 }` before it checks `ended()`. The test's `w.up` returns on the same tick that spawned the connect's supervisor thread. When that thread is scheduled only after the kill (CI: 4 vCPUs, 2199 tests in parallel), the halted old worker writes `Reconnecting { n: 1 }` and returns. The new supervisor then sees `Reconnecting`, not `Stalled`, both at its own start and on the `Stalled` event ("a stale report starts nothing"), and starts no cycle. The link stays `Reconnecting { n: 1 }` for good, and `ConnState::Failed` never shows: "timed out waiting for the end shows".

It is not a missed wake-up in `World::until` (it ticks every 2 ms) and not a slow but legitimate step: once the race is lost the state never changes again, so a longer wait would not help. The oracle (the old restarts' cell emptied, the held secret kept for the new connect, D-SSH2-88/89) is untouched: no assertion was changed.

Fix: before it starts its own supervisor and kills the helper, the test takes the connect's supervisor out (`Life::take_supervisor`) and `stop()`s it (halt + join). The old worker has then ended before the drop and cannot write the link state after it.

Shares the cause (fixed by the same change or the same three lines):
- `ssh_conn::lifecycle::tests::a_retry_of_a_kept_place_rebuilds_the_link_after_an_edit_or_a_version_end` (the other `ends_with` user)
- `ssh_conn::flow_tab_tests::a_kept_failed_row_menu_offers_disconnect_which_ends_the_place`
- `ssh_conn::flow_tab_tests::remove_and_a_disconnect_after_a_give_up_close_every_tab`
- `ssh_conn::flow_err_tests::a_drop_shows_reconnecting_1_2_3_then_offline_and_retry_comes_back` (via `gate_reconnects`)

Not affected: `remote_lifecycle_tests.rs` and `remote_terminal_tests.rs` also start their own supervisor, but their places have no connect supervisor (fake backend `connector` → `None`); they pass under the forced interleaving.

### Latent product edge (not changed, for the leader)
A halted supervisor whose thread starts after the halt while the link is `Stalled` still writes `Reconnecting { n: 1 }` once (`supervisor.rs` `Worker::run`, then `cycle`). In the product only one supervisor runs per link, so the only effect is that a place closed during a drop, before its supervisor thread ran, can get one "reconnecting" state before `Closed`. A guard in `Worker::run` (`!self.ended()` before the first `cycle`) would make "Dropping it stops it" hold strictly; that touches `crates/vr-remote/src/supervisor.rs` plus a vr-remote test. Not needed for CI green; own task if wanted.

## Red / green proof (BASE-3, BASE-51)
Forced interleaving: a temporary mutation in `crates/vr-remote/src/supervisor.rs` (copied to `qa-artifacts/FR-CI2/supervisor.rs.orig` first): the worker thread sleeps 300 ms at its start, and 200 ms more when it was not halted, so a halted supervisor always runs its start before a live one looks at the state (the losing CI interleaving, made certain).

Red (mutation + original test file from `git show HEAD:`):
```
test ssh_conn::lifecycle::tests::a_retry_of_a_kept_place_rebuilds_the_link_after_an_edit_or_a_version_end ... FAILED
test ssh_conn::lifecycle::tests::a_retry_that_rebuilds_the_link_empties_the_old_restarts_cell ... FAILED
thread '...a_retry_that_rebuilds_the_link_empties_the_old_restarts_cell' panicked at crates/vr-ide/src/ssh_conn/lifecycle_tests.rs:492:13:
timed out waiting for the end shows
test result: FAILED. 2 passed; 2 failed; ... finished in 10.01s
```
Same line and message as CI.

Red, the same mutation on the flow tests (before their fix):
```
test ssh_conn::flow_err_tests::a_drop_shows_reconnecting_1_2_3_then_offline_and_retry_comes_back ... FAILED
test ssh_conn::flow_tab_tests::a_kept_failed_row_menu_offers_disconnect_which_ends_the_place ... FAILED
test ssh_conn::flow_tab_tests::remove_and_a_disconnect_after_a_give_up_close_every_tab ... FAILED
timed out waiting for offline; state Some(Busy(Reconnecting { n: 1 })); ...
test result: FAILED. 28 passed; 3 failed; ...
```

Green (mutation + fixed tests):
```
cargo test -p vr-ide --lib --locked -- ssh_conn::lifecycle::tests::a_retry_
test result: ok. 4 passed; 0 failed; ... finished in 3.14s
cargo test -p vr-ide --lib --locked -- ssh_conn::flow_tab ssh_conn::flow_err ssh_conn::lifecycle remote_lifecycle
test result: ok. 106 passed; 0 failed; ... finished in 25.63s
cargo test -p vr-ide --lib --locked -- remote_terminal
test result: ok. 37 passed; 0 failed; ...
```
Mutation undone with `cp qa-artifacts/FR-CI2/supervisor.rs.orig crates/vr-remote/src/supervisor.rs`; `cmp` equal (`supervisor-restored`); `git diff --stat` shows no change in `crates/vr-remote`.

## Full CI-like run (leader's scope addition)
`qa-artifacts/FR-CI2/ci-run.sh` through `run-heavy.sh`: the workflow's env (`CARGO_INCREMENTAL=0 CARGO_TERM_COLOR=never RUST_BACKTRACE=1`), a prebuild, then `systemd-run --user --pipe --wait --collect` (shallow process tree) `taskset -c 0-3` `cargo test --workspace --locked --no-fail-fast -- --skip remote_guard_`. Log: `qa-artifacts/FR-CI2/ci-run.log`. It ran with the `lifecycle_tests.rs` fix in place (the flow-test fixes came after; they are test-only and passed in the final lib run).
```
Running as unit: run-u5915.service
Running unittests src/lib.rs (.../vr_ide-5208474a92104c84)   <- same binary hash as CI
running 2199 tests
sum over all 86 test binaries: passed 3709, failed 0
CPU time consumed: 8min 3.911s
== exit 0
```
Failing tests in the whole CI command: none. Reds with a different cause: none found.
`dist/server/*/vr-server` was taken as is (built 2026-12-14 05:11); since then only `crates/vr-core/src/testutil.rs` (test-only) changed under the helper's sources, so CI's fresh helper build is the same helper.

## Final runs
```
cargo fmt -- crates/vr-ide/src/ssh_conn/lifecycle_tests.rs crates/vr-ide/src/ssh_conn/flow_tab_tests.rs crates/vr-ide/src/ssh_conn/flow_err_tests.rs   (no further change)
run-heavy.sh cargo test -p vr-ide --lib --locked
test result: ok. 2187 passed; 0 failed; 12 ignored; 0 measured; 0 filtered out; finished in 66.83s
run-heavy.sh cargo clippy -p vr-ide --all-targets --locked -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 59.11s
```
Nothing left running; `qa-artifacts/FR-CI2/target` and `target-ci` removed (logs, scripts and file copies kept as evidence).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| End a place's supervisor and wait for it | `remote/lifecycle.rs` (`Life::take_supervisor`), `vr-remote` `Supervisor::stop` | reused both; the same pair the registry uses when a place cannot be added |
| Wait for a state | `World::until` | reused, unchanged (10 s kept) |
| `wait_workers` (S2-26c) | `ssh_conn/lifecycle.rs:323` | not needed: the race is in the supervisor thread, not in the registry's workers |

## Failure cases
- CI-only timing (a thread scheduled late under load): the cause; proven by the forced interleaving, red before / green after.
- Test depending on process-tree depth: n-a here: nothing in these tests walks the process tree (fake masters, in-process helper); the CI-like run under `systemd-run` passed.
- An event missed between ticks: n-a: `World::until` ticks every 2 ms and reads the state, not an event; the state itself never changed.
- Stray or real ssh: n-a: the fakes start no ssh (`FakeBackend`, `FakeConnectors`).

## Self-review
- No assertion, timeout or wait changed; only the setup order (old supervisor ended before the drop).
- `stop()` joins the old worker; that worker either blocks in `recv` (gets `Msg::Stop`) or starts, sees `Connected` and the stop, and exits: the join cannot hang.
- Comments say what the code does, not its history.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | forced-interleaving mutation: red 2/4 (`lifecycle`) and 3/31 (`flow_*`) with the CI message, green 4/4, 106/106, 37/37 after |
| BASE-37 | pass | CI log read; full CI command under systemd-run, 4 CPUs, workflow env, `--no-fail-fast`: 0 failures, same lib binary hash as CI |
| BASE-11 | pass | no checkout/restore/stash/reset; original test file read with `git show HEAD:` into qa-artifacts |
| BASE-16 | pass | reused `Life::take_supervisor`, `Supervisor::stop`, `World::until`; `wait_workers` considered, not applicable (Reuse table) |
| COST-26 | pass | related modules for the red/green runs; one vr-ide lib run and one clippy at the end; heavy commands through run-heavy.sh |
| BASE-51 | pass | supervisor.rs copied before the mutation, restored with cp, cmp equal |
| BASE-54 | pass | builds only under qa-artifacts/FR-CI2 (CARGO_TARGET_DIR); only its target folders removed |
| BASE-38 | pass | cargo fmt only on the 3 changed files |
| BASE-25 | n-a | no guard command named for this task; the profile's remote_guard meta test is a merge check of a row (D173) |
| DESIGN-9 | n-a | no outward HTTP; `gh api` read-only for the CI log |
| BASE-34 | pass | one guard refusal (a multi-file `sed -n` read) answered with separate reads, not routed around |
| BASE-14 | pass | long runs as background tasks, read once on completion; no polling loops |
| BASE-24 | pass | nothing staged or committed |
| COST-5 | pass | nothing left running; the stopped load loop's burners checked gone |
| COST-8 | pass | edits with the Edit tool; no inline scripts writing project files |
| BASE-6 | pass | the added comments say what the code does |
| BASE-19 | pass | notes started before the first change, updated per step |
| COST-31 | pass | `## Failure cases` above |

SEC note (D-SSH2-88/89/90): the oracle is unchanged; no wait lengthened.

DONE FR-CI2
