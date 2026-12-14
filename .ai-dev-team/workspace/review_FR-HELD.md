# Review FR-HELD (diff 400e0239..0be01a47, worktree .worktrees/fr-held)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

### [major / security low] crates/vr-ide/src/ssh_conn/lifecycle.rs:114-118 (with registry.rs:165-170, 739-768): D-SSH2-89 / D-SSH2-88 revised, Disconnect during the keyring write leaves a held secret behind (CWE-226)
Data path: `on_up` (registry.rs:731) starts `Storing` → the user picks Disconnect → `disconnect` calls `drop_held()` (empties `view.held` and the cell) → `end_conn` ends the place (`take_owned`), but `view.storing` stays → the keyring worker comes back refused → `pump_storing` (registry.rs:752-763) sees `st.binding == binding(view.entry)` and sets `view.held = Some(..)` again.
Scenario: the Secret Service is locked, so its unlock prompt is open while the write waits (the `GatedSets` rig models this case). The user clicks Disconnect in vr-ide, then closes the keyring prompt. The typed password is held again after the Disconnect. The next user Connect gets it from `on_secret_question` (registry.rs:871-875) without asking. D-SSH2-89 says "Disconnect drops the view's held typed secret too (next Connect asks again)". The binding is the same (no SEC-S2-9 breach), so the impact is that the secret lives past the event that should end it, and the decision's promise is broken in a state the user can reach.
Tests: the `disconnect` case of `the_reconnects_copy_goes_on_rejection_edit_disconnect_remove_and_place_close` disconnects only after `w.until("held", holds)`, so the gate is already released. No test disconnects while the write is still pending.
The same late re-fill follows a reconnect AuthFailed drop. It is harmless there because `follow_links` drops again on every tick while the link shows AuthFailed. It also follows Remove when the view is kept because an attempt is running (`gone`).
Fix: make a pending write unholdable when the held secret is dropped. Add `hold: bool` to `Storing` (set to true in `on_up`). In `ConnView::drop_held`, also do `if let Some(st) = &mut self.storing { st.hold = false; }`. In `pump_storing`, hold or copy only `if st.hold && st.binding == ...`. Keep `storing` itself, because `remove()` and the `has_password` flag still need it. Add the red test: in `refusing_world`, keep the gate, `connect_typed`, `disconnect`, drop the gate, `until(!storing)`, then assert `!holds` and an empty cell. A new Connect must emit `AskSecret`.

### [minor] crates/vr-ide/src/ssh_conn/registry.rs:1362: the rebuild-retry path takes `live` without emptying its cell
Scenario: retry with rebuild (Login/Version/Protocol failure or an edited entry) runs `v.live.take()` and then `retire_owned`. The old restarter's `SharedHeld` keeps its copy while it retires. The `take_owned` change (lifecycle.rs:86-89) says "a restart still running gets no held secret", and this second take-out path breaks that rule. The binding is the same and an edited entry was already dropped by `set_entries`, so no secret reaches another binding.
Fix: after `v.live.take()` at registry.rs:1362, empty `live.held` as `take_owned` does, or move the clear into one `LiveConn::forget_held()` used by both paths.

## Probes with no finding
- The binding that `pump_storing` compares, `binding(live.entry, held.kind) == held.binding`, equals the check in `connector::give_secret`: the restarter's `entry` is the same `entry` as `LiveConn.entry` (place(), registry.rs:1671 and 1738), with the kind filter and binding filter. On a mismatch the cell is left as it is, so the check fails closed.
- Kind: a password copy and a passphrase copy are kept apart by `h.kind == kind` in `give_secret`, and by the `expected` kind of the entry's auth.
- Race between Edit and the copy: everything runs on the UI thread in sequence. An Edit before the copy fails the `view.entry` check. An Edit after the copy trips `set_entries`' `live_stale` → `drop_held`.
- Place close: `take_owned` empties the cell. A later `pump_storing` finds `live == None` and fills no cell.
- Zeroize: `Secret` wraps `Zeroizing<Vec<u8>>`. `Held::copy` makes a new zeroizing value, and the dropped `Option`s zero it.

## Rule check FR-HELD
| Rule | Status | Evidence |
|---|---|---|
| SEC-S2-9 | pass | registry.rs:758-761 copies only when it matches `LiveConn.entry`; give_secret filter (connector.rs:293-296); test a_late_held_secret_of_another_binding_never_reaches_the_reconnects + mut1-binding.log |
| SEC-S2-10 | pass | remove() drop_held first (lifecycle.rs:165); the view is gone with its `storing` rx unless an attempt runs (that edge is in finding 1); case `remove` |
| AC-11 | pass | pump_storing view.entry check + set_entries live_stale; an_edit_while_the_keyring_write_runs_holds_nothing_for_the_reconnects, mut4-edit.log |
| D-SSH2-5 / 88 rev / 89 | fail | memory only and dropped on AuthFailed, Edit and Remove, but Disconnect while the keyring write is pending re-holds the secret: finding 1 |
| BASE-3 | pass | red.log 2 failed on base; mut1..mut4 each red; the missing pending-write Disconnect test is in finding 1 |
| BASE-16 | pass | Held::copy shared by place() and pump_storing; SharedHeld, drop_held, give_secret reused |
| USER-13 | pass | grant decided in code by binding digest; no model or user choice added |
| USER-21 | pass | added test data names only host.example, moved.example |

## Files read
- git diff 400e0239..0be01a47 (lifecycle.rs, registry.rs, lifecycle_tests.rs)
- 0be01a47: ssh_conn/registry.rs (ConnView, drop_held, LiveConn, Held, Storing, set_entries, pump, on_up, pump_storing, on_secret_question, finish_conn, retry rebuild path, place), ssh_conn/lifecycle.rs (take_owned, disconnect, end_conn, remove, follow_links), ssh_conn/connector.rs (HeldCopy, SharedHeld, answer_on_thread, give_secret), ssh_conn/model.rs (Secret), remote/lifecycle.rs (disconnect_place_then, end_place head)
- $TEAM_WS/04_dev_FR-HELD.md, decisions.md (D-SSH2-5, 85, 88, 88 rev, 89), qa-artifacts/FR-HELD/{red,mut1..4}.log

## Round 1 re-check (d7336c25)
Round diff 0be01a47..d7336c25 (registry.rs, lifecycle.rs, lifecycle_tests.rs).

- Finding 1 (major, Disconnect during a pending keyring write): **closed**. `Storing.hold` is set to true in `on_up` (registry.rs:743-748). `ConnView::drop_held` sets it to false on a pending write (registry.rs:173-175). `pump_storing` holds or copies only when `st.hold` is true (registry.rs:770). `storing` itself stays, so `remove()`'s pending-delete logic and the `has_password` flag on a successful write are unchanged. Tests: `a_disconnect_while_the_keyring_write_runs_leaves_nothing_held_and_the_next_connect_asks` checks that nothing is held, the cell is empty, the next Connect emits AskSecret and `typed` is never sent. `a_remove_whose_view_stays_for_an_attempt_holds_nothing_when_the_write_is_refused_later` covers the kept-view Remove edge. Both fail on 0be01a47 (r1-red.log) and under mutation M5 (r1-mut5-hold.log, lines 2113 and 2149).
- Finding 2 (minor, the retry rebuild kept the old cell): **closed**. `ConnView::take_live` now empties the cell. Both take-out paths use it (lifecycle.rs:85 `take_owned`, registry.rs:1380 `retry`). `view.held` is left alone, so the new connect's `place()` still copies it. Test `a_retry_that_rebuilds_the_link_empties_the_old_restarts_cell` fails on base and under M6 (r1-mut6-take-live.log). M6 also turns the earlier `close` case red. The other callers of `take_live` (attempt_tests.rs:1774, 1925, 2025) only `end()` the connection, so the new side effect breaks none of them.
- Probes:
  - A fresh `on_up` builds a new `Storing { hold: true }` that replaces the old one, so `hold = false` never carries into a later write.
  - `hold` is read only in the refused branch, so a successful store is unaffected.
  - A dismissed attempt (Stop, Disconnect, Remove) returns early in `on_up` and leaves a pending `Storing` alone, which is what the Remove test relies on.
  - `drop_held` on a stale Edit or an AuthFailed reconnect now also cancels a pending hold. That is fail-safe (the user is asked again) and matches AC-11 and D-SSH2-5.
  - Nothing closed earlier has reopened. The SEC-S2-9 binding checks, the Edit and Remove drops, and the place-close clear are unchanged. r1-ssh.log `359 passed; 0 failed`, r1-rel.log `121 passed`, r1-e2e.log `15 passed`, clippy and fmt logs clean.
- New findings: none.

## Rule check FR-HELD r1
| Rule | Status | Evidence |
|---|---|---|
| SEC-S2-9 | pass | binding checks unchanged (registry.rs:770-779, connector give_secret) |
| SEC-S2-10 | pass | Remove with a kept view holds nothing (new test, r1-mut5) |
| AC-11 | pass | stale Edit → drop_held also cancels a pending hold; earlier tests still green (r1-ssh.log) |
| D-SSH2-5 / D-SSH2-88 revised / D-SSH2-89 | pass | Disconnect during the pending write → nothing held, next Connect asks (new test, r1-red, r1-mut5) |
| BASE-3 | pass | 3 new tests red on 0be01a47 (r1-red.log), M5 and M6 red |
| BASE-16 | pass | one cell clear in `take_live`, used by both take-out paths; `drop_held` extended rather than duplicated |
| USER-13 | pass | hold and drop decided in code |
| USER-21 | pass | no new names; test hosts stay *.example |

Files read (r1): the round diff; d7336c25 attempt_tests.rs:1765-1790 and 1918-1935 (take_live callers); qa-artifacts/FR-HELD r1-*.log.

Verdict r1: APPROVED
