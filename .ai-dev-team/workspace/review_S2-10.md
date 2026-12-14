# Review S2-10 — Attempt machine (commit 11ec9a61, diff d3e5d729..11ec9a61)

Reviewer (opus), code + security in one pass. No builds or tests run (COST-2); test and clippy results taken from the notes.

## Findings

[major] crates/vr-ide/src/ssh_conn/registry.rs:1026-1073 — SEC-S2-19 / SEC-S2-30 fail: Test connection takes no per-id lock and runs beside a connect of the same id
Scenario: a saved entry is connecting (or connecting in another window, which holds `ssh-locks/<id>`). The user opens Edit for it and presses Test connection. `test()` checks only the 16 cap, never `lock_id` or `view.attempt`, so a second master logs in to the same server at the same time. Each attempt can get one grant, so two secrets go out together. Both attempts can also hold a host-key question for the same connection. SEC-S2-19 says "Test connection counts as an attempt. At most one attempt per connection id runs at a time across vr-ide windows". SEC-S2-30 allows one pending host-key dialog per connection.
Fix: in `test()`, when `entry.id` names a saved view that is busy, end with `TestDone Err((Fail::OtherWindow, None))` (or a busy class). Otherwise call `attempt::lock_id(&state_dir, &entry.id)`: `Ok(None)` → `TestDone Err(OtherWindow)`, `Ok(Some(l))` → `NewAttempt.lock = Some(l)`. In `connect()`, refuse while a `TestRun` with the same id runs. Add tests for both orders and for a lock held by another window.

[major] crates/vr-ide/src/ssh_conn/registry.rs:588-591, 619-625 — D-SSH2-20 rejected: an OTP prompt after a correct password shows "password rejected"
Scenario (reachable once S2-10b classifies prompts): a Password entry on a server with two-factor sign-in through keyboard-interactive (password, then "Verification code:" or a Duo menu). The stored password is right and is granted. The OTP prompt is `Ask::Other`, so it is refused, but `needs_input` sets nothing because `granted` is set. AuthFailed then shows `Rejected(Password)` and drops `held`. The user retypes the same correct password and gets the same result on every try. They never get NeedsInput, which is the spec's "prepare it in a terminal" outcome (spec l.352). The stated reason for the change is not reachable: a Key entry's master runs with `PasswordAuthentication=no -o KbdInteractiveAuthentication=no` (SEC-S2-13). A server re-asking after a wrong password repeats the prompt that was classified Password, and `on_secret_question` already refuses it without a verdict. So the only real "Other after a grant" case is a second factor.
Fix: `Ask::Other` always calls `a.set_verdict(Fail::NeedsInput { jump: false }, None)` (the first verdict wins). Keep the after-grant suppression only for the wrong-kind branch of `on_secret_question`. Change `one_secret_per_attempt_and_only_to_the_expected_prompt` so it no longer asks `Other` after the grant, and add `an_otp_prompt_after_a_granted_password_needs_input`.

[major, uncertain] crates/vr-ide/src/ssh_conn/registry.rs:1035-1039 — a test refused at the 16 cap never sends TestDone
Scenario: 16 connections are live and the user presses Test connection. Only `Notice(TooManyConnections, entry.id)` is pushed (for a new form, an id that is in no view). Every other way out of `test()` ends in `TestDone`. The form's "Testing…" line (UI spec S3-d) has no result to show and keeps [Test connection] dimmed. This is uncertain because the S2-14 and S2-19 consumers are not built yet.
Fix: also push `TestDone { form, result: Err((Fail::HelperFailed, text_details(<too many text>))) }`, or pin in a test that the router ends the form's Testing line on that notice.

[minor] crates/vr-ide/src/ssh_conn/registry.rs:382-385 — a Stop that lands after the worker sent `Connected` still opens the place
Scenario: the user presses Stop just after the worker's last `stopped()` check (attempt.rs:487). `stop()` sets `dismissed`, but `pump` places the `Connected` message anyway.
Fix: on `Done::Connected` with `a.dismissed`, take the `place()` Err path (helper shutdown and master end on a worker, lock dropped there) and set the state to Idle.

[minor] crates/vr-ide/src/ssh_conn/attempt_tests.rs — the brief's failure case "a retry reusing a token or pid" has no test
The code is sound: each run makes a new `AskpassQuestions` (with `Token::random`) and a new attempt number, and a stale number is refused. Nothing pins a second connect after a failure registering `(pid, n+1)`.
Fix: after a failure, `retry`, then assert that `rig.attempts()` has two different numbers and that a question tagged with the first number is refused.

[minor] $TEAM_WS/04_dev_S2-10.md "Rule compliance" — the AC rows do not match the spec
The notes' evidence for AC-4, AC-5 and AC-6 belongs to other criteria: spec AC-4 is the unknown host key, AC-5 the changed key and AC-6 the wrong stored password. AC-3 and AC-4 also cannot pass end to end until S2-10b, because `ask_of` refuses every text prompt (D-SSH2-16 Q5).
Fix: renumber the rows and mark AC-3 and AC-4 "logic pass (fake prompts); end to end after S2-10b".

Deviations judged:
- `set_entries`: OK.
- `cancel_test`: OK.
- Per-id lock kept in `LiveConn` while connected: OK. Until S2-11, a place closed by the old close path leaves `live` set, and the connection stays connected for `connect()`. S2-11 must release it.
- `set_secret_flag`: OK; `Store::change` does a locked read-modify-write.
- KeyringAfterMismatch → dialog for User / SecretMismatch stop for Automatic: OK; `grant` deletes the mismatch first (SEC-S2-9).
- D-SSH2-20: rejected (finding 2).
- The `ask_of` swap: nothing blocks it. S2-10b needs GHost from the worker on `Msg::Spawned`, which means a small `MasterHandle` config accessor.

Brief failure cases with no defect found:
- secret stored before the login is up
- second grant in one attempt
- stop after a cancelled `wait_up` (attempt.rs:446)
- `ssh -G` more than once per connect
- master left behind after a test or a failure
- lock leak on an error path
- secret in a String, Debug or error text (`Secret` is zeroizing, `Debug` prints `***`)
- held secret after auth failure (minor 1)
- store written before success (minor 3)

## Files read
- crates/vr-ide/src/ssh_conn/attempt.rs (all)
- crates/vr-ide/src/ssh_conn/registry.rs (all)
- crates/vr-ide/src/ssh_conn/attempt_tests.rs: names, 384-600
- diffs of ssh_conn/mod.rs, places.rs, i18n/mod.rs, i18n/ssh/{en,vi}_attempt.toml
- callee checks: ssh_conn/store.rs:384-430 (`set_secret_flag` / `change`), ssh_conn/model.rs:152-180 (`Secret`), vr-remote/src/ssh/control.rs:150-193 (`plan`)
- $TEAM_WS: 04_dev_S2-10.md, 02_tasks-ssh2.md row S2-10, 02_threat-model-ssh2.md SEC-S2-9…20 and 30, decisions D-SSH2-16/18/20, spec AC-3…6

## Rule check S2-10
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass (logic) | keyring grant without a prompt, test `typed_secret_is_stored_only_after_the_login_succeeded`; end to end after S2-10b (`ask_of`) |
| AC-4 | pass (logic) | host-key dialog one at a time, accept/refuse/timeout tests; prod prompts refused until S2-10b |
| AC-5 | pass | `fail_of` HostKeyChanged + `changed_key_hint`, no accept path; `changed_host_key_shows_the_hint_of_the_saved_host` |
| AC-6 | pass | one grant per attempt, second prompt refused, AuthFailed → Rejected, no loop |
| SEC-S2-9 | pass | binding checked for held (registry.rs:645) and keyring grants; held dropped on binding change (set_entries) |
| SEC-S2-12 | pass | secret only through `Reply::secret`; master env = askpass vars only |
| SEC-S2-13 | pass | master through vr-remote `spawn_master`; every exit after spawn ends it (attempt.rs:444-491) |
| SEC-S2-16 | pass | kind must match, Default never, one grant, stale attempt refused; see finding 2 for the verdict |
| SEC-S2-17 | pass | Automatic refused (HostKeyUnknown), only before any grant, one pending |
| SEC-S2-18 | pass | hint from the saved host/port, which passed `store::target` validation; text only |
| SEC-S2-19 | fail | finding 1 (test attempt without the per-id lock) |
| SEC-S2-20 | pass | `details` sanitize, one line, ≤ 512 B tail |
| SEC-S2-30 | fail | 17th refused (pass), but a test and a connect of one id can each hold a host-key question (finding 1) |
| USER-13 | pass | grant/refuse/stop/automation decisions all in code |
| USER-21 | pass | added lines use box.example / *.example placeholders only |
| USER-22 | n-a | nothing removed |

CHANGES_REQUESTED

## Round 1 re-check (diff 11ec9a61..1916e5a4)

Reviewer (opus). Read only this round's diff plus the callees it touches. No builds or tests run (COST-2). Logs checked: r1-red.log (6 new tests fail on 11ec9a61), r1-green.log (`173 passed; 0 failed`), r1-mut5a/5b (each regression test fails under its mutation), r1-clippy.log (exit 0).

Round-0 findings:
1. Fixed. `test()` refuses when the id is in use in this window (`in_use`: attempt, live, Connected, or a running test). It then takes `attempt::lock_id` (Ok(None) → OtherWindow), and the lock lives in the test's `Attempt`. `connect()` refuses while `testing(id)`. Both orders, another window, and a connected id are each tested in `a_test_and_a_connect_of_one_id_exclude_each_other`. The lock is released on every test end because `pump` takes every ended run out with `tests.remove(i)` and `finish_test` consumes it. The worker ends the test master before it sends `Tested`/`Failed`/`Stopped` (attempt.rs:445-466), so the lock drops after the master is gone. Because `flock` is per open file description and `CLOEXEC` is set, the same process cannot get the lock twice.
2. Fixed, per D-SSH2-22. `Ask::Other` always sets `NeedsInput` (the first verdict wins). The after-grant suppression stays only on the wrong-kind branch. `an_otp_prompt_after_a_granted_password_needs_input` covers it.
3. Fixed. The cap refusal ends with one `TestDone`. In addition, a refused or timed-out host key on a test now ends with `Err(HostKeyUnknown)`, which matches UI spec S4 ("host key not accepted"). `outcome` returns a notice only for `HostKeyEnd::Refused/TimedOut`, so the `(None, Some(_))` arm cannot catch any other case. `answer_host_key` does not set `dismissed`, so that arm is reached.
4. Fixed. For a `Connected` arriving on a dismissed attempt, `end_on_worker(Some(remote), master, link, lock)` runs helper shutdown, then master end, then lock drop. That is the same body as the `place()` Err path, now shared. The state goes to Idle, and no `live` or place is kept.
5. Fixed. The retry test and the token test were proven by mutation.
6. Fixed. The AC-3…6 rows now match spec AC-3…6.

No secret and no lock leaks on the new early returns. `typed: Option<Secret>` is dropped (zeroizing) on every early return of `test()`. Only the `start` failure return holds the lock, and it drops it. `connect()`'s new `testing` return comes before `lock_id`. The dismissed-`Connected` branch carries no secret: `Reached` has none, and `a.typed`/`a.given` drop with the `Attempt`.

## Findings (round 1)

[minor, uncertain] crates/vr-ide/src/ssh_conn/registry.rs:991-992, 1086-1088 — refusals inside this window read "connecting in another window"
Scenario: the user opens Edit on a connection that is connected in this window and presses Test connection. The result is `Err((OtherWindow, "…in this window…"))`. UI spec S3-d shows only the class text after `✗`, and S1 gives OtherWindow `· Retry` with no Details. So the form shows `✗ connecting in another window`, and the new `in_use`/`testing` texts are never seen. The reverse case is the same: Connect while this window tests the id gives the row `! connecting in another window · Retry`. The cap refusal shows the HelperFailed class text. This is uncertain because the S2-14/S2-19 consumers are not built yet. The OtherWindow class was my own round-0 suggestion.
Fix (leader decision; no S2-10 code change): either S2-19 wiring shows `details`, when present, after the class text for OtherWindow and HelperFailed (one UI-spec line in S3-d and S1), or the leader adds a "busy in this window" class to `model::Fail`. The first option is the smaller change.

[minor] crates/vr-ide/src/ssh_conn/attempt_tests.rs:1330-1345 — `a_stop_after_the_login_came_up_…` reaches the new branch only by timing
Scenario: the test waits for the "root" log and then sleeps 200 ms. On a slow runner, the worker may not have sent `Connected` yet. The stop then takes the worker's own `stopped()` path, and the test still passes without running the `Done::Connected if a.dismissed` branch. It never fails falsely, but its coverage depends on the runner's speed. The red log shows that it does reach the branch on this machine.
Fix (optional): have the fake backend's `start_helper` hand back a `Remote` whose shutdown logs "shutdown". Then also assert that `count("shutdown") == 1` happens before `end`. Or accept the test as it is.

Note, not a finding: after a raced Stop, or a refused place, the worker holds the id lock until the master ends. If the user connects again in that gap, they briefly get `OtherWindow`. This is the right trade-off, because the lock must not drop before the master is gone (SEC-S2-19).

## Files read (round 1)
- `git diff 11ec9a61 1916e5a4` (registry.rs, attempt_tests.rs, i18n/ssh/{en,vi}_attempt.toml)
- registry.rs at 1916e5a4: 180-530 (Attempt, pump, step), 600-690, 766-900 (outcome, finish_conn, finish_test), 950-1215 (connect, stop, test, cancel_test, answers)
- attempt.rs at 1916e5a4: 322-340 (`Reached`), 400-540 (worker end paths, `IdLock`, `lock_id`)
- $TEAM_WS: 04_dev_S2-10.md "Fix round 1", decisions D-SSH2-22 / D-SSH2-28, 02_ui-spec-ssh2.md S1 row 164 and S3-d, qa-artifacts/S2-10/r1-*.log

## Rule check S2-10
| Rule | Status | Evidence |
|---|---|---|
| AC-4 | pass (logic) | a test with a refused or timed-out host key ends with one `TestDone Err(HostKeyUnknown)`; `a_test_whose_host_key_was_not_accepted_ends_with_one_result` |
| AC-6 | pass | wrong-kind or repeated prompt after a grant: still refused with no verdict; `one_secret_per_attempt_and_only_to_the_expected_prompt` |
| SEC-S2-12 | pass | no new secret path; early returns drop `Secret` (zeroizing) |
| SEC-S2-13 | pass | dismissed `Connected`: helper → master → lock on a worker (`end_on_worker`); test master ended by the worker before its lock drops |
| SEC-S2-16 | pass | D-SSH2-22: `Ask::Other` always NeedsInput; one grant per attempt unchanged; `an_otp_prompt_after_a_granted_password_needs_input` |
| SEC-S2-19 | pass | test ⇄ connect exclusion in both orders, in this window (`in_use` / `testing`) and across windows (`lock_id`); lock held for the whole test |
| SEC-S2-20 | pass | new details are fixed i18n texts through `text_details` |
| SEC-S2-30 | pass | test and connect of one id never run together, so there is at most one host-key question per id; cap refusal ends the test |
| COST-31 | pass | round-1 failure cases match the diff; none marked n-a with the defect present |
| USER-13 | pass | refusals and ordering all decided in code |
| USER-21 | pass | new texts and tests use placeholders only |
| USER-22 | n-a | nothing removed |

APPROVED
