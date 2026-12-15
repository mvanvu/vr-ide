# FR-MEM Flaky typed_secret_is_stored_only_after_the_login_succeeded

## Progress
- Read MemoryStore (crates/vr-ide/src/ssh_conn/secret_store.rs) and the test (crates/vr-ide/src/ssh_conn/attempt_tests.rs:1139). Suspected cause confirmed in code: `set` records the call in `begin` (lock 1), releases, encodes, then inserts the value under a second lock; `delete` the same.
- Red proof started: backup at `$TEAM_WS/qa-artifacts/FR-MEM/secret_store.rs.orig`; temporary mutation = 300 ms sleep between `begin(Set)` and the value insert in `MemoryStore::set` (widens the existing window, no logic change).

## Failure cases
- Two-lock publish race in a test double (Set recorded, value not yet stored): test crates/vr-ide/src/ssh_conn/attempt_tests.rs::typed_secret_is_stored_only_after_the_login_succeeded (red under widened window, green after fix).
- Same race on Delete (call recorded, value still present): fixed by the same one-lock change; covered by the sweep (no test waits on a Delete count then reads `holds`, see Sweep).
- Get: call recorded, then waits at `hold_gets`, then reads: a reader of `calls()` sees the Get before the read; no test reads a value as a result of a Get count, so n-a.
- CI-only timing: green run under `systemd-run --user --pipe --wait` + `taskset -c 0-3` (see Evidence).
- Red proof result (mutation on base code, 3 runs): 3/3 FAILED at attempt_tests.rs:1155 `assertion failed: w.store.holds(&id, SecretKind::Password)` — the exact CI message. Restored with `cp`, `cmp` clean.
- Fix applied; same 300 ms sleep put inside the locked section of the fixed `set`: test passes (`1 passed`, 0.31 s). Sleep removed with `cp` from `secret_store.rs.fixed`, `cmp` clean.
- Related runs, 200 repeats and clippy done (Evidence below).

## Cause
`MemoryStore::set` (test-only, crates/vr-ide/src/ssh_conn/secret_store.rs) recorded the call in `begin` under the state lock, let the lock go, encoded the value and took the lock again to insert it. The test's worker thread stores the secret; the test thread polls `sets == 1` and then reads `holds`. When the poll landed between the two lock sections it saw the Set call but no value. `delete` had the same two-section shape. Production stores are not involved (product behaviour unchanged; the test's oracle is correct).

## Fix
`begin` now returns the still-held `MutexGuard` on success; `set` and `delete` change `values` through that guard, so the call record and its effect become visible together. `get` drops the guard before `hold_gets` (unchanged order: record, hold, read), so tests can still read `calls()` while a get is held. The failure-injection path (`fail`) still records the call and answers the error; an encode error still comes after the record. The test's assertions are untouched.

## Sweep
- All `MemoryStore` users (`grep -rn MemoryStore crates/vr-ide/src`): attempt_tests, lifecycle_tests (`GatedSets` wraps `inner.set`), flow_form_tests (`deletes()`), flow_err_tests, flow_tab_tests, actions_tests, secret_store_tests, ssh_form_tests (`Spy` wraps `inner.set`/`delete`), session_tests, reload_tests. Every wrapper delegates to `MemoryStore::set`/`delete`, so the one-lock fix covers them; no other test waits on a call count and then reads values in a second step that the wrappers could split (Spy's `late` error is answered after the value is stored, by design). The only wait on a Set count followed by a value read is attempt_tests.rs:1154-1155 (this task). No test file change needed.

## Evidence
- Red (base + widened window): 3/3 `FAILED ... assertion failed: w.store.holds(&id, SecretKind::Password)`.
- Green (fix + same widened window): `test ssh_conn::attempt::tests::typed_secret_is_stored_only_after_the_login_succeeded ... ok`.
- CI-like (`systemd-run --user --pipe --wait` + `taskset -c 0-3`), test binary built with `cargo test -p vr-ide --lib --locked --no-run` through run-heavy:
  - `ssh_conn`: `test result: ok. 361 passed; 0 failed; 2 ignored; ... 1836 filtered out; finished in 17.50s`
  - flaky test x200: `passed=200 fails=0`
  - `ssh_form` under systemd-run: 7 insta snapshot tests failed with `cargo metadata failed ... No such file or directory` (cargo not on PATH inside the unit — environment, not code); rerun through `run-heavy.sh cargo test -p vr-ide --lib --locked ssh_form`: `test result: ok. 35 passed; 0 failed`.
- `rustfmt --edition 2024 --check crates/vr-ide/src/ssh_conn/secret_store.rs`: clean.
- `run-heavy.sh cargo clippy -p vr-ide --all-targets --locked -- -D warnings`: `Finished dev profile` (no warnings).

## Files changed
- crates/vr-ide/src/ssh_conn/secret_store.rs (#[cfg(test)] MemoryStore only)

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| wait helper | attempt_tests.rs `World::until` | reused unchanged |
| atomic record+effect | MemoryStore `lock`/`begin` | extended `begin` to return its guard; no new helper |

## Self-review
- No deadlock: `set`/`delete` hold only the state lock; `get` drops it before `hold_gets`; `encode` takes no lock; wrappers (GatedSets, Spy) take their own gates before calling inner, never while holding the inner lock.
- Production code untouched; oracle assertions untouched.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | red 3/3 with widened window on base, green on fix with same window, 200/200 under CI-like |
| BASE-37 | pass | systemd-run --user --pipe --wait + taskset -c 0-3 runs above |
| BASE-16 | pass | reused `until`, extended existing `begin` |
| BASE-11 | pass | no checkout/restore/stash/reset; undo via cp + cmp |
| BASE-51 | pass | copies in qa-artifacts/FR-MEM, cp + cmp after each mutation |
| BASE-54 | pass | CARGO_TARGET_DIR and logs only in qa-artifacts/FR-MEM |
| BASE-38 | pass | rustfmt only on secret_store.rs |
| BASE-14 | pass | long runs in background, no polling |
| BASE-24 | pass | nothing staged or committed |
| BASE-34 | pass | no denied step routed around |
| COST-26 | pass | related set only (ssh_conn, ssh_form), heavy commands via run-heavy.sh |
| COST-31 | pass | ## Failure cases written before the fix |
| COST-5 | pass | nothing left running |

- SEC oracle (brief line): test assertions unchanged; the race was fixed in the test double.
- Scratch folder `$TEAM_WS/qa-artifacts/FR-MEM/` (target dir + file copies) left in place: removing it was denied in this session; the leader may remove it.
