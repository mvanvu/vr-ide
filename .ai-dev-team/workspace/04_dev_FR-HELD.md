# FR-HELD Held typed secret reaches automatic reconnects (D-SSH2-88 revised)

Worktree `.worktrees/fr-held`, branch `team/fr-held` from master 400e0239.

## Progress
- read D-SSH2-5, D-SSH2-85, D-SSH2-88 (+ 05:12 revision), 04_dev_P5-A.md; read registry.rs (ConnView, pump, on_up, pump_storing, place, set_entries), connector.rs (HeldCopy, SharedHeld, give_secret), lifecycle.rs (take_owned, disconnect, end_conn, remove, follow_links), lifecycle_tests.rs rig.

## Design
- Root cause: `pump_storing` puts the typed secret the keyring refused into `view.held` only; the live connection's restarts read `LiveConn.held` (a `SharedHeld` cell filled once in `place()` from `view.held`). The keyring write usually ends after `place()`, so the cell stays empty and every reconnect asks.
- Fix (registry.rs `pump_storing`): when the refused secret is held, it is also copied into the live connection's cell, but only when its binding equals the binding of the entry the live connection was made with (`LiveConn.entry`) for that kind; else the cell is left alone (SEC-S2-9: the restarts never get a secret of another binding; their own `give_secret` check stays as the second guard).
- Drop rules (same as P5-A): reconnect AuthFailed (follow_links → drop_held), binding Edit (set_entries → drop_held), Remove (drop_held first). Disconnect (D-SSH2-88 revised, brief): `lifecycle::disconnect` drops the held secret, view and cell; `take_owned` empties the cell of the connection it takes out, so a restart still running while the connection ends gets nothing.

## Failure cases
- Late keyring refusal (after place) reaches the reconnects: test `crates/vr-ide/src/ssh_conn/lifecycle_tests.rs::a_typed_secret_the_keyring_refused_after_the_place_reaches_the_reconnects`
- Copy dropped on reconnect AuthFailed, binding Edit, Disconnect, Remove; place close empties the ending connection's cell: test `lifecycle_tests.rs::the_reconnects_copy_goes_on_rejection_edit_disconnect_remove_and_place_close` (five cases)
- Fail-open on binding mismatch (held secret of the saved entry, live connection made with another binding): test `lifecycle_tests.rs::a_late_held_secret_of_another_binding_never_reaches_the_reconnects`
- Stale entry copies after Edit (Edit saved while the keyring write runs): test `lifecycle_tests.rs::an_edit_while_the_keyring_write_runs_holds_nothing_for_the_reconnects`
- Secret kept after Remove: test `the_reconnects_copy_goes_..._place_close` case `remove` (view and cell empty)
- Ownership by ID / fail closed in a permission check: the cell is filled only on an exact binding match with the live connection's entry; the restarter's own binding check stays (n-a for other ID paths: no new entry path).
- Size limits, time limits on outward calls: n-a: no new input, no outward call.
- Concurrent writer / crash halfway on files: n-a: no file write added (memory only, D-SSH2-5).

## Progress (cont.)
- Red tests written (4 in lifecycle_tests.rs, new section at the end); red run on unchanged source → red.log.
- Fix in registry.rs (pump_storing, Held::copy) and lifecycle.rs (disconnect, take_owned); green runs; rustfmt on the 3 files; mutation red proofs; guard; e2e once.

## Files changed (worktree, uncommitted; leader stages by name)
- crates/vr-ide/src/ssh_conn/registry.rs — `pump_storing`: a held secret also goes into the live connection's `SharedHeld` cell when the binding matches `LiveConn.entry`; `Held::copy()` (also used by `place()` instead of its inline copy).
- crates/vr-ide/src/ssh_conn/lifecycle.rs — `disconnect`: `drop_held()` first (view and cell); `take_owned`: empties the cell of the connection it takes out. Held-cell plumbing only (FR-DISC shares the file).
- crates/vr-ide/src/ssh_conn/lifecycle_tests.rs — `GatedSets` test keyring (writes wait at a gate, then the inner MemoryStore refuses them), helpers `refusing_world`, `connect_typed`, `restarts_cell`, `cell_text`, `holds`; 4 tests.
- Not changed: connector.rs (its `give_secret` binding filter already fails closed), actions.rs, commands/, ui/, i18n/, secret_store.rs.

## Tests added
| Test | Proves | Red evidence |
|---|---|---|
| lifecycle_tests.rs::a_typed_secret_the_keyring_refused_after_the_place_reaches_the_reconnects | keyring refusal after place() → reconnect gets `typed` without asking | on base: red.log, line 1969 `left: None right: Some("typed")` |
| lifecycle_tests.rs::the_reconnects_copy_goes_on_rejection_edit_disconnect_remove_and_place_close | copy dropped on reconnect AuthFailed, binding Edit, Disconnect, Remove (view + cell); place close empties the cell | on base: red.log line 1994 (copy never there); mutation without disconnect's drop_held → mut2-disconnect.log `disconnect: the held secret is gone`; mutation without take_owned's clear → mut3-take-owned.log `close: the restarts' copy is gone left: Some("typed")` |
| lifecycle_tests.rs::a_late_held_secret_of_another_binding_never_reaches_the_reconnects | SEC-S2-9: held for the saved entry, not copied to a live connection made with another binding; restart sends nothing (NeedsInput) | ok on base (cell never filled); mutation of the live-binding check to `true` → mut1-binding.log `bound to another entry left: Some("typed") right: None` |
| lifecycle_tests.rs::an_edit_while_the_keyring_write_runs_holds_nothing_for_the_reconnects | AC-11: Edit of host while the write runs → nothing held, cell empty | ok on base (existing view.entry check); mutation of that check to `true` → mut4-edit.log FAILED at line 2085 |

## Commands run + result (logs in $TEAM_WS/qa-artifacts/FR-HELD/)
All cargo through `$TEAM_BIN/run-heavy.sh`, CARGO_TARGET_DIR=qa-artifacts/FR-HELD/target, CARGO_PROFILE_DEV_DEBUG=0.
- red (tests only, source unchanged): red.log `test result: FAILED. 2 passed; 2 failed` (the two guard tests pass on base, as expected).
- `cargo test -p vr-ide --lib ssh_conn` → green-ssh.log `test result: ok. 356 passed; 0 failed; 2 ignored; 0 measured; 1836 filtered out; finished in 16.23s` (4 new tests ok).
- `cargo test -p vr-ide --lib -- remote_lifecycle places session remote::` → green-rel.log `test result: ok. 121 passed; 0 failed; 0 ignored`.
- `cargo test -p vr-ide --test ssh_e2e` → e2e.log `test result: ok. 15 passed; 0 failed; finished in 32.05s`.
- BASE-51 mutations (mutate.sh, final.sh): copies in qa-artifacts/FR-HELD/green/, each mutation undone with `cp`, then `cmp` → mutate.log and final.log `restored: same registry, lifecycle`.
- guard: `rustfmt --edition 2024 --check` on the 3 changed files → fmt.log empty, exit 0; `cargo clippy --workspace --all-targets -- -D warnings` → clippy.log `Finished dev profile`, exit 0, no warnings.
- USER-21 scan of added lines: hosts only host.example, moved.example; no key files, accounts or other names.

## Deviations from the plan
- Disconnect now drops the view's held secret too (not only the restarts' copy): D-SSH2-88 revised and the brief list Disconnect among the drop events, so the user's next Connect after a Disconnect asks again. Closing the place by its section (not a Disconnect) only empties the ending connection's cell; the view's held copy stays for the user's next connect as D-SSH2-5 allows.

## Out-of-scope issues noticed
- none.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| shared cell the restarts read | connector.rs | reused `SharedHeld` / `HeldCopy` |
| drop view + cell | registry.rs | reused `ConnView::drop_held` (Disconnect) |
| binding digest | secret_store.rs | reused `secret_store::binding` |
| copy of a held secret | registry.rs `place()` | extracted `Held::copy()`, used by `place()` and `pump_storing` |
| restarts' secret check | connector.rs `give_secret` | reused unchanged (second binding guard) |
| keyring whose write waits | secret_store.rs MemoryStore (`hold_gets` only) | test-local `GatedSets` wrapper over MemoryStore in lifecycle_tests.rs (secret_store.rs not in the task's files) |

## Self-review
- Late arrival: pump_storing runs at each registry pump; the cell is written under its mutex, the restart thread reads it under the same mutex at each prompt. Checked.
- Binding: two checks before the cell: view.entry (saved entry, existing) and LiveConn.entry (connection's own); the restarter re-checks against its own entry copy. A mismatch leaves the cell untouched (not cleared: a matching copy already there stays). Checked.
- Drops: AuthFailed (follow_links → drop_held), Edit (set_entries → drop_held when the view's or cell's binding differs), Remove (drop_held first), Disconnect (drop_held first), place close (take_owned clears the cell). Each covered by a case of the drop test.
- Zeroizing: `Secret` copies are new `Secret` values, dropped by replacing `Option` with `None` (as P5-A). Checked.
- No new thread, state, file write or UI text.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | 2 tests red on unchanged source (red.log), 2 guard tests red by mutation (mut1-binding.log, mut4-edit.log), drop paths red by mutation (mut2, mut3); all green (green-ssh.log) |. Round 1: 3 tests red on 0be01a47 (r1-red.log), green (r1-ssh.log); mutations r1-mut5-hold.log, r1-mut6-take-live.log red
| BASE-14 | pass | every cargo run in the background; turn ended while waiting |
| BASE-16 | pass | `## Reuse`: SharedHeld, HeldCopy, drop_held, secret_store::binding, give_secret; Held::copy shared by place() and pump_storing |. Round 1: one take-out path, `ConnView::take_live` empties the cell, used by take_owned and the rebuild retry
| BASE-51 | pass | copies in qa-artifacts/FR-HELD/green/ (and base/), mutations undone with cp, `cmp` identical (mutate.log, final.log) |. Round 1: copies r1-base/ (before) and r1-green/, mutations undone with cp, r1.log `restored: same registry, lifecycle`
| COST-26 | pass | only `--lib ssh_conn`, `-- remote_lifecycle places session remote::`, the 4 named tests, and `--test ssh_e2e` once |
| AC-11 | pass | case `edit` of the drop test; an_edit_while_the_keyring_write_runs_holds_nothing_for_the_reconnects |
| USER-13 "vr-ide code is the primary decision maker. Every decision that code can make deterministically ... is made by vr-ide code, not left to the model or to the user." | pass | whether a reconnect gets the held secret is decided in code by the binding digest; no new question to the user |
| USER-20 "there is NO one-Rust-build-at-a-time rule in this repo. Cargo commands go through run-heavy with heavy_slots sized from the machine, so several may run at once." | pass | all cargo commands through `$TEAM_BIN/run-heavy.sh` |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | added lines name only host.example, moved.example |

## Threat-model and decision requirements
- SEC-S2-9: pass — pump_storing copies only on a binding match with LiveConn.entry (test a_late_held_secret_of_another_binding_never_reaches_the_reconnects); a secret reaches the restarts only with the binding of the connection's own entry; mismatch never sends (test above; restarter check unchanged).
- SEC-S2-10: pass — (test the_reconnects_copy_goes_on_rejection_edit_disconnect_remove_and_place_close, case remove) Remove drops the view's and the cell's copy first.
- D-SSH2-5 / D-SSH2-88 revised: pass — memory only (no keyring or file write added), dropped on reconnect AuthFailed, binding Edit, Disconnect, Remove.

## Round 1 (review_FR-HELD.md on 0be01a47)
| # | Finding | Reply | Fix | Red test | Red evidence (0be01a47 + new tests) | Green |
|---|---|---|---|---|---|---|
| 1 | [major / security low, CWE-226] Disconnect (or Remove with the view kept for an attempt) while the keyring write is pending: a later refusal holds the secret again | fixed | registry.rs: `Storing.hold` (true from `on_up`); `ConnView::drop_held` sets it false on a pending write; `pump_storing` holds and copies only when `st.hold` (and the binding checks as before). `storing` itself is kept (Remove's pending id and the has_password flag still read it) | lifecycle_tests.rs::a_disconnect_while_the_keyring_write_runs_leaves_nothing_held_and_the_next_connect_asks; lifecycle_tests.rs::a_remove_whose_view_stays_for_an_attempt_holds_nothing_when_the_write_is_refused_later | r1-red.log: `dropped by the Disconnect` (line 2113), `dropped by the Remove` (line 2149) | ok |
| 2 | [minor] rebuild retry takes `live` out without emptying its cell | fixed | registry.rs: `ConnView::take_live` empties the cell of the connection it takes out; the rebuild retry (`registry::retry`) and `lifecycle::take_owned` both use it (the inline clear in take_owned is gone) | lifecycle_tests.rs::a_retry_that_rebuilds_the_link_empties_the_old_restarts_cell | r1-red.log: `the old restarts' copy left: Some("held") right: None` (line 2173) | ok |

- Test support: lifecycle_tests.rs Rig `helper_gate` (a connect's helper start waits while the test holds it, so an attempt outlives its stop and Remove keeps the view); helper `asks`.
- Remove test: the first connect fails after the login (no helper) and leaves the keyring write pending; a second connect waits at its helper start; Remove keeps the view for it; the refusal then holds nothing.
- Mutations (BASE-51, r1.sh): M5 `st.hold &&` removed → r1-mut5-hold.log: both finding-1 tests FAILED (`dropped by the Disconnect`, `dropped by the Remove`); M6 `take_live` without the clear → r1-mut6-take-live.log: retry test FAILED (`the old restarts' copy`) and the `close` case (`close: the restarts' copy is gone`). Undone with `cp` from r1-green/; `cmp` → `restored: same registry, lifecycle`.
- Commands (run-heavy, CARGO_TARGET_DIR=qa-artifacts/FR-HELD/target):
  - `cargo test -p vr-ide --lib ssh_conn` → r1-ssh.log `test result: ok. 359 passed; 0 failed; 2 ignored; finished in 16.23s` (3 new ok).
  - `-- remote_lifecycle places session remote::` → r1-rel.log `test result: ok. 121 passed; 0 failed`.
  - `--test ssh_e2e` → r1-e2e.log `test result: ok. 15 passed; 0 failed; finished in 31.89s`.
  - guard: rustfmt --check on the 3 files → exit 0; `cargo clippy --workspace --all-targets -- -D warnings` → exit 0, `Finished dev profile`.
- USER-21: round-1 added lines name no host (tests reuse `refusing_world` host.example and the rig's entries).

### New states (round 1)
- `Storing.hold` (a flag on the pending keyring write). Quit: the view and its write go with the window, nothing written to disk. Cancel/Esc (Stop): unchanged (on_up already stores nothing for a dismissed attempt). Error halfway (keyring error): the refusal path, now gated by `hold`. Input changing (Edit): set_entries → drop_held sets `hold = false` when stale; the binding check stays. Second request (a new connect that types again): `on_up` makes a new `Storing` with `hold: true` for the new secret. Concurrent writer: everything runs on the UI thread; the keyring worker only sends on the channel. A write that never returns: `storing` stays `Some` as before (no new wait), and nothing is held. Tests: the two finding-1 tests (loss/leak cases).

nothing left running: every background task ended (its completion was reported); no process started by this task is still running.
