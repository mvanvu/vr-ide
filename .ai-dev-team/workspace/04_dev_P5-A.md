# P5-A Phase 5 fixes: stale saved-connection copies (D-SSH2-85)

Worktree `.worktrees/p5-a`, branch `team/p5-a` from master fda9864e.

## Progress
- read findings C1, C2, C3 (verdicts), M4, S1, S2, S3; read registry.rs, connector.rs, lifecycle.rs, actions.rs (store paths), secret_store.rs grant, places.rs refill_ssh, remote/lifecycle.rs retry_place.

## Design (chosen)
- C1: the view's `entry` always takes the newest saved entry (set_entries no longer skips a busy view); each attempt keeps its own copy (`Attempt.entry`) of the entry it was started with and uses it for its target, its askpass registration, its failure text and the connection it becomes. The next Connect/Retry reads `view.entry`, so it uses the edit.
- Edited during an attempt: a secret prompt whose binding under the attempt's entry differs from the view's current entry gets nothing (NeedsInput, as the existing "edited sign-in kind" rule); a typed secret is stored only when the binding still matches the current entry, never after a stop (S3).
- C2/C3-part: `LiveConn.entry` records the entry the connection was made with. `registry::retry` rebuilds the link (retire_owned + fresh user connect that refills the place, the existing login-stop path) when the link stopped for a login, ended with Version/Protocol (not retryable), or the saved target/sign-in differs from the one the connection was made with. `place()` refills the kept place only when its target equals the new one; otherwise the old place's unsaved text is kept in the recovery folder (as S8 Discard does), the old place closes, and the connection gets a new place (one place per id).
- S1: `secret_store::grant_current` (used by a running attempt and by the restarts): a mismatch whose stored secret is bound to the entry saved in the store file now is refused and kept (`GrantError::Newer`); only a secret that matches neither is deleted (SEC-S2-9 "recomputed from the current entry").
- S2: the restarts read the held secret from a cell shared with the registry (`LiveConn.held`); `ConnView::drop_held` clears both; the state pass drops it on a reconnect AuthFailed; an Edit of a binding field drops it (set_entries, also for a busy or live view).
- S3: `on_up` stores nothing for a dismissed attempt; `registry::stop` drops the typed copy; Remove keeps the id on pending_delete when an attempt still ran.
- M4: `registry::kept_place` = the live place, else the place a login-stop retry left (refill) while it is still in the window with this id; Disconnect, Remove and the S7/S8 facts use it.

## Failure cases
- C1 Edit saved while an attempt runs: test `crates/vr-ide/src/ssh_conn/attempt_tests.rs::an_edit_saved_while_connecting_is_used_by_the_next_retry`
- C2 Retry after a login stop with an edited host: test `crates/vr-ide/src/ssh_conn/lifecycle_tests.rs::a_retry_after_a_login_stop_with_an_edited_host_connects_there_in_one_place`
- C3-part Retry on a kept Failed place after an Edit / a Version end (unedited GaveUp keeps the supervisor retry): test `lifecycle_tests.rs::a_retry_of_a_kept_place_rebuilds_the_link_after_an_edit_or_a_version_end`
- S1 restart deletes a newer secret: test `lifecycle_tests.rs::a_restart_neither_gives_nor_deletes_a_secret_bound_to_the_entry_saved_since`
- S1 running attempt (another window's Edit not read yet): test `lifecycle_tests.rs::a_connect_keeps_a_secret_bound_to_an_entry_saved_by_another_window`
- S2 held secret after reconnect AuthFailed: test `lifecycle_tests.rs::a_held_secret_rejected_on_a_reconnect_is_dropped_and_never_sent_again`
- S2 held secret after an Edit in the restarts: test `lifecycle_tests.rs::an_edit_of_a_binding_field_drops_the_held_secret_from_the_restarts`
- S3 keyring write racing Remove: test `attempt_tests.rs::a_remove_during_the_login_stores_no_typed_secret_and_keeps_the_id_pending`
- M4 place left by a failed login-stop retry: test `lifecycle_tests.rs::a_place_left_by_a_failed_login_stop_retry_is_closed_by_disconnect_and_remove`
- Store file crash halfway / concurrent writer: n-a: no new store writes (`grant_current` only reads).
- Time limit on outward calls: n-a: no new outward call.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| rebuild a kept place's link | brief, registry::retry | reused the login-stop path (retire_owned + connect_with + refill) |
| close a place without a dialog | remote/lifecycle.rs | reused `disconnect_place_then(app, p, None)` |
| keep unsaved text of a closing place | actions.rs leave(), app.rs | reused `App::keep_discarded` + `quit.kept` notice (as S8 Discard) |
| docs of a place | `grep -rn "fn place_docs"` | reused `actions::place_docs` (now pub(super)) |
| read the saved entry | store.rs | reused `Store::load` + `List::get` |

## Files changed (worktree, uncommitted; leader stages by name)
crates/vr-ide/src/ssh_conn/registry.rs
crates/vr-ide/src/ssh_conn/connector.rs
crates/vr-ide/src/ssh_conn/lifecycle.rs
crates/vr-ide/src/ssh_conn/actions.rs   (Connect/Edit arm, place_of, place_docs visibility only; leave_facts untouched)
crates/vr-ide/src/ssh_conn/secret_store.rs
crates/vr-ide/src/ssh_conn/lifecycle_tests.rs  (new section at the end)
crates/vr-ide/src/ssh_conn/attempt_tests.rs    (new section at the end)
Not changed: places.rs, remote/lifecycle.rs (not needed: the decision lives in registry::retry).

Proposed commit message: "Apply an Edit at the next connect, rebuild a kept link after an Edit or a version end, and keep secrets bound to the saved entry (P5-A)"

## Round 0 continuation (second developer, opus)
- test1.log was a partial compile log (the run ended with the first developer); reran from the start.
- No compile errors in the new tests; no code change was needed in this continuation.
- `cargo test -p vr-ide --lib ssh_conn` (run-heavy) → `qa-artifacts/P5-A/test2.log`: `test result: ok. 345 passed; 0 failed; 2 ignored; 1834 filtered out; finished in 17.14s`, 0 warnings; all 9 new tests listed `ok`.
- Related: `cargo test -p vr-ide --lib -- remote_lifecycle places session remote::` → `test3.log`: `test result: ok. 121 passed; 0 failed; 0 ignored; 2060 filtered out; finished in 5.59s`.
- Red proof on base (BASE-3, BASE-51): the 5 source files copied to `qa-artifacts/P5-A/copies/`, each replaced by `git show fda9864e:<path>`, test files kept; the 9 new tests run → `red.log`: `0 passed; 9 failed`. Copies put back with `cp`; `cmp` of all 5 against the copies: identical. Rerun on the restored tree → `green.log`: `9 passed; 0 failed`.

| Finding | Test | Red on fda9864e | Green now |
|---|---|---|---|
| C1 | attempt_tests.rs::an_edit_saved_while_connecting_is_used_by_the_next_retry | `timed out waiting for refusal` (set_entries skips the busy view, so the attempt still has the old entry: its prompt goes on to the user; the Retry host check after it is the same root) | ok |
| C2 | lifecycle_tests.rs::a_retry_after_a_login_stop_with_an_edited_host_connects_there_in_one_place | `timed out waiting for connected` (refill_ssh refuses the other target → HelperFailed) | ok |
| C3-part | lifecycle_tests.rs::a_retry_of_a_kept_place_rebuilds_the_link_after_an_edit_or_a_version_end | `a new connect: edit true` left false right true (GaveUp + Edit only reruns the old Restarter) | ok |
| S1 restart | lifecycle_tests.rs::a_restart_neither_gives_nor_deletes_a_secret_bound_to_the_entry_saved_since | `the secret of the saved entry is kept` (deleted) | ok |
| S1 connect | lifecycle_tests.rs::a_connect_keeps_a_secret_bound_to_an_entry_saved_by_another_window | `timed out waiting for refused` (secret deleted, user asked) | ok |
| S2 reconnect | lifecycle_tests.rs::a_held_secret_rejected_on_a_reconnect_is_dropped_and_never_sent_again | `dropped` (held secret still there) | ok |
| S2 Edit | lifecycle_tests.rs::an_edit_of_a_binding_field_drops_the_held_secret_from_the_restarts | left `Err(Login(AuthFailed))` right `NeedsInput` (old copy sent) | ok |
| S3 | attempt_tests.rs::a_remove_during_the_login_stores_no_typed_secret_and_keeps_the_id_pending | `nothing stored for the removed id` left 1 right 0 | ok |
| M4 | lifecycle_tests.rs::a_place_left_by_a_failed_login_stop_retry_is_closed_by_disconnect_and_remove | `removing false` (place stays after Disconnect) | ok |

- Guard as written (`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`, run-heavy) → `guard.log`: exit 0, `Finished dev profile`; this covers clippy `-p vr-ide --all-targets -D warnings`.
- USER-21 scan of added lines: hosts only `box.example`, `moved.example`; no key files, accounts or other names.

## Self-review (continuation)
- C1: set_entries now updates a busy view's entry; the attempt keeps `Attempt.entry` (Arc) for target, failure text and the Up it becomes; prompts whose binding changed since are refused with NeedsInput; `on_up` stores no typed secret for a dismissed attempt or a changed binding; `pump_storing` holds a typed secret in memory only while the binding still matches. Checked.
- C2/C3-part: `retry` rebuilds when Failed with Login/Version/Protocol or when `same_link(live.entry, view.entry)` differs (target + auth; `start_folder` excluded on purpose: only a fresh connect reads it and the kept place keeps its folders). `place()` leaves an old place on another target via `leave_old_place` (D-SSH2-87); `end_place` closes editor terminals of the conn id, which at that point has no new tabs yet. Checked.
- S1: `grant_current` reads the store file only on a mismatch, on the keyring worker / askpass thread (not the UI thread). An unreadable store falls back to grant's delete rule (fail closed on secret use; a secret is never given on a mismatch). Checked.
- S2: the restarts read a `SharedHeld` cell; `drop_held` clears both. Checked.
- M4: `kept_place` only returns a refill place still in the window as this id's and not live. Checked.
- Out-of-scope issue noticed (pre-existing, not changed): a typed secret whose keyring write fails is put in `view.held` by `pump_storing`, which usually runs after `place()` built the restarts' held cell, so the restarts do not get that in-memory copy (same as before P5-A, where the Restarter copied `v.held` at place time). With the shared cell now in place, `pump_storing` could also set `live.held`; left for the leader to decide (BASE-56).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-9 | pass | lifecycle_tests.rs::a_place_left_by_a_failed_login_stop_retry_is_closed_by_disconnect_and_remove (Disconnect ends the kept place); related remote_lifecycle set 121 ok |
| AC-10 | pass | a_retry_of_a_kept_place_rebuilds_the_link_after_an_edit_or_a_version_end (unedited GaveUp keeps the supervisor's Retry); a_held_secret_rejected_on_a_reconnect_is_dropped_and_never_sent_again |
| AC-11 | pass | a_restart_neither_gives_nor_deletes_a_secret_bound_to_the_entry_saved_since; an_edit_of_a_binding_field_drops_the_held_secret_from_the_restarts; existing Edit-deletes tests in ssh_conn (345 ok) |
| BASE-3 | pass | round 0: 9 tests red on fda9864e (red.log), green (green.log). Round 1: 4 tests red on 4ce627a1 (r1-redA.log), the S3 guard test red with only the on_up guard removed (r1-redB.log), 5/5 green (r1-green.log); waits are event conditions with a cap, the helper hold is a mutex guard, no timing oracle |
| BASE-14 | pass | every cargo run in the background through run-heavy; turn ended while waiting |
| BASE-16 | pass | `## Reuse` table: retire_owned/connect_with path, disconnect_place_then, keep_discarded + quit.kept, place_docs, Store::load. Round 1: S8 Discard and leave_old_place share `actions::keep_and_tell` |
| BASE-51 | pass | round 0: qa-artifacts/P5-A/copies/, cmp identical for 5 files. Round 1: qa-artifacts/P5-A/copies-r1/ (registry, actions, lifecycle), restored with cp, `cmp` identical (r1 output "same registry/actions/lifecycle") |
| COST-26 | pass | only ssh_conn + remote_lifecycle/places/session/remote:: filters and the 9 named tests; no full suite |
| USER-20 "there is NO one-Rust-build-at-a-time rule in this repo. Cargo commands go through run-heavy with heavy_slots sized from the machine (project-profiling step 7), so several may run at once" | pass | all cargo commands through `$TEAM_BIN/run-heavy.sh` with CARGO_TARGET_DIR under qa-artifacts/P5-A |
| USER-13 "vr-ide code is the primary decision maker. Every decision that code can make deterministically (switching accounts, clearing context, answering or refusing prompts while away, choosing the next task, retrying, merging when checks pass, picking defaults) is made by vr-ide code, not left to the model or to the user." | pass | rebuild vs supervisor retry, old-place handling and secret refusal are decided in code (registry::retry, place, grant_current); no new question to the user |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | added-line scan: only *.example hosts |

## Threat-model and decision requirements
- SEC-S2-9 (round 1, CWE-451): pass — no secret goes to an attempt whose binding differs from the saved entry on any path (on_secret_question, on_keyring, answer_secret), and S5/S9 dialogs name the attempt's own entry; tests in `## Round 1`.
- SEC-S2-9: pass — secret_store.rs grant_current; tests a_restart_neither_gives_nor_deletes_a_secret_bound_to_the_entry_saved_since, a_connect_keeps_a_secret_bound_to_an_entry_saved_by_another_window; a mismatch matching neither entry is still deleted (existing mismatch tests green).
- SEC-S2-10: pass — attempt_tests.rs::a_remove_during_the_login_stores_no_typed_secret_and_keeps_the_id_pending (0 sets, id on pending_delete).
- D-SSH2-5: pass — held secret dropped on reconnect AuthFailed (lifecycle.rs follow_links), on a binding Edit (set_entries → drop_held incl. the live copy), on Remove/stop; tests a_held_secret_rejected_on_a_reconnect_is_dropped_and_never_sent_again, an_edit_of_a_binding_field_drops_the_held_secret_from_the_restarts.

Context size at hand-back: ~75k tokens.

## Status at first hand-over (context limit, COST-16)
- Done: all code changes above; `cargo check -p vr-ide --all-targets` exit 0 with no warnings BEFORE the tests were added (log `qa-artifacts/P5-A/check1.log`).
- unverified: tree not compiled since the tests were appended to lifecycle_tests.rs / attempt_tests.rs and rustfmt ran on the 7 files.
- Running when handed over: `cargo test -p vr-ide --lib ssh_conn` → `$TEAM_WS/qa-artifacts/P5-A/test1.log` (result not read).
- Left (next agent):
  1. Read test1.log; fix compile errors in the new tests (likely spots: `lines(..).contains(&"refuse:c".into())` type inference → use `.to_string()`; `ends_with` borrow of `w.app.places.ssh_mut` while calling `w.until` – the `live` borrow ends before `until`, should be fine; `Launch` alias = `vr_remote::supervisor::Attempt`).
  2. Green: all ssh_conn tests; also run `cargo test -p vr-ide --lib remote_lifecycle places session` (related: retry_place callers, refill_ssh, session place_of).
  3. Red proof (BASE-3/BASE-51): copy the 5 changed source files to `qa-artifacts/P5-A/`, `git show fda9864e:<path>` each over the worktree file (keep the two test files), run the 9 new tests, record each failing line, `cp` the copies back and `cmp` them. All new tests use only APIs that exist at fda9864e (set_entries, retry, stop, remove, disconnect, hold, holds_secret, storing, wait_workers, Store::save, Draft::of).
  4. clippy `-p vr-ide --all-targets -- -D warnings`; profile guard as written; fill `## Rule compliance` and run `$TEAM_BIN/rule-checks.sh notes-table`.
- Behaviour notes for review:
  - Edit during an attempt: the row's entry updates at once (name shows), the attempt keeps `Attempt.entry`; a secret prompt whose binding differs from the saved entry is refused with NeedsInput (no keyring read, no dialog); a typed secret is not stored then.
  - `GrantError::Newer` → restart stops NeedsInput; a connect refuses with verdict NeedsInput (no dialog).
  - Remove keeps the id on pending_delete when an attempt still ran (Secret Service), so the next start's retry deletes anything that slipped in.
  - Rebuild on Version/Protocol closes the connection's editor terminal tabs (retire_owned), as the login-stop retry does (D-SSH2-59).
  - Refill on another target: unsaved text kept via keep_discarded then the old place closes without the S8 dialog; when keeping fails the old place stays, detached (`conn = None`), with the error shown. Leader may want this confirmed (product choice; no menu change).

## Round 1 (fix round 1 on 4ce627a1)
Findings: review_P5-A.md (1 major, 2 minor), 05_qc_report.md `## P5-A (QC, 4ce627a1)` (1 low).

| # | Finding | Fix | Red test | Red evidence | Green |
|---|---|---|---|---|---|
| 1 | [major, CWE-451] S9/S5 dialog names the edited host while the attempt contacts the old one; on_keyring asks without the binding check | registry.rs: `edited_since(ctx, kind)` (binding of the attempt's entry vs the saved one), used by on_secret_question and on_keyring (refuse, NeedsInput, nobody asked); `answer_secret` refuses a typed secret when the saved entry's binding changed since the dialog opened (NeedsInput, nothing typed kept); `registry::attempt_entry(app, id, n)`; actions.rs `asked_entry` = attempt's entry, else entry_of, for AskHostKey and AskSecret | attempt_tests.rs::an_edit_saved_while_the_keyring_answers_asks_nobody_and_gives_nothing; attempt_tests.rs::a_password_typed_after_an_edit_of_the_host_is_not_given; actions_tests.rs::a_host_key_question_names_the_host_its_attempt_contacts_after_an_edit | on 4ce627a1: `timed out waiting for refusal` (AskSecret pushed instead); `timed out waiting for refusal` (typed password given); dialog text `First connection to web-prod: moved.example, port 22` | ok |
| 2 | [minor] Remove clears the held secret only after cleanup took `v.live` | lifecycle.rs remove: `v.drop_held()` first (with take_refill), the later call removed; doc updated | lifecycle_tests.rs::remove_drops_the_held_secret_the_restarts_read | on 4ce627a1: `the restarts' copy is gone` | ok |
| 3 | [minor, BASE-16] leave_old_place repeats S8 Discard's keep-and-notice | actions.rs `keep_and_tell(app, docs) -> Result<(), String>`, used by `leave` (Discard arm) and registry `leave_old_place` | n-a: behaviour-preserving refactor; covered by existing S8 Discard tests (actions_tests kept-copies message) and a_retry_after_a_login_stop_with_an_edited_host_connects_there_in_one_place, all green in r1-ssh.log | — | ok |
| 4 | [low, qc] on_up `dismissed` guard not covered on its own | no code change; new test checks the guard's own effect: a Stop after the login, while the helper starts (helper start held by the rig's `helper` mutex), never shows Busy(StartingHelper) and stores nothing | attempt_tests.rs::a_stop_after_the_login_neither_starts_the_helper_on_screen_nor_stores_the_secret | current tree with only `if a.test \|\| a.dismissed {` → `if a.test {` in on_up: `assertion left != right failed: left: Busy(StartingHelper)` (r1-redB.log; the existing S3 test stays ok there, as qc found). The second panic in that log (PoisonError in the rig's start_helper) comes from the failed test dropping the held mutex | ok |

- Test support: secret_store.rs `MemoryStore::hold_gets()` (cfg(test)): every `get` is recorded, then waits on a gate the test holds (a keyring on its unlock prompt). Deterministic: the test waits for the recorded Get before saving the Edit.
- Commands (all run-heavy, CARGO_TARGET_DIR=qa-artifacts/P5-A/target):
  - red on 4ce627a1 (tests + test gate only): r1-red.log `1 passed; 4 failed` (item 4 test ok as expected).
  - green: `cargo test -p vr-ide --lib ssh_conn` → r1-ssh.log `ok. 350 passed; 0 failed; 2 ignored`; related `-- remote_lifecycle places session remote::` → r1-rel.log `ok. 121 passed; 0 failed`.
  - red replay with copies (BASE-51): registry/actions/lifecycle copied to copies-r1/, 4ce627a1 versions put back → r1-redA.log `1 passed; 4 failed` (same 4); copies back; then on_up guard mutation → r1-redB.log `1 failed` (new test), restored by `cp`; `cmp` same registry, actions, lifecycle.
  - guard as written: r1-guard.log exit 0 (`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`).
  - green rerun on the restored tree: r1-green.log `ok. 5 passed; 0 failed`.
- USER-21: round-1 added lines name only box.example / moved.example / host.example.

### New states (round 1)
- Branch "secret refused because the saved entry's binding changed" (on_keyring, answer_secret): the attempt's prompt is refused, verdict NeedsInput, the master's login ends and the row shows NeedsInput; Stop/Esc meanwhile: the existing stop path (dismissed, Idle); a second Edit: compared again at the next prompt/answer; no thread, no stored value added. The next Connect/Retry uses the saved entry (C1). Tests: the two attempt tests above.

### Rule compliance (round 1 rows changed)
BASE-3, BASE-16, BASE-51 rows above updated; SEC-S2-9 line added under `## Threat-model and decision requirements`. Context size: ~120k tokens.
