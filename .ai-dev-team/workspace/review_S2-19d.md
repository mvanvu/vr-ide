# Review S2-19d (code + security, one pass)

Diff: `git -C .worktrees/s2-19d diff 95cc7096 7d4a199a` (actions.rs +33/-4, mod.rs +2, flow_err_tests.rs new).

## Findings

[major] crates/vr-ide/src/ssh_conn/actions.rs:576 and :625 — AC-4 / F5: the 120 s timeout notice still shows twice in the real order; the timeout test hides it
Scenario: registry `since` is the tick time when the question arrived (registry.rs:736); the dialog's deadline is `app.now()` when S4 opened (ssh_dialogs.rs:405-413), the same time or a little later, so the registry's timer fires in the same tick or earlier. In tick k, `ssh_conn::tick` runs first (app.rs:1394): registry.rs:635-641 refuses (`host_key_end = TimedOut`) and `actions::tick` has nothing to route yet. Then `commands::dialog::tick` (app.rs:1395, dialog.rs:298-307) times out the dialog: `timed_out` shows `hk_timeout` and only queues `Answer::HostKey{accept:false}`. Real ssh exits a few ms after the askpass refusal (`wait_up` returns on exit, master.rs:725), well within the 50 ms poll (event_loop.rs:18). So in tick k+1 `registry::tick` finishes the attempt and queues `Notice(HostKeyTimeout)`, and `actions::tick` routes events **before** answers (actions.rs:157-162). `route` finds no `hk_told` mark (it is only pushed later in that pass by `answered`), so it shows `hk_timeout` again: two notices. The `answered` mark pushed afterwards stays until the next Connect. Cancel and Esc are fine: their answer is queued before the registry refuses.
The test misses it: `an_unanswered_host_key_closes_after_two_minutes_with_one_timeout_notice` (flow_err_tests.rs:877-882) ticks twice and only then scripts the master's end (`end_next`). The fake master (flow_err_tests.rs:204-222) never exits because of a refusal, so the mark always comes before the notice. That is the order real ssh almost never produces, so the test passes on the wrong behaviour.
Fix: make the skip not depend on the order. Before routing events in `actions::tick`, mark each `Answer::HostKey{id, attempt, accept:false}` still queued in `app.ssh.dialogs.answers` whose `(id, attempt)` is in `asked`. Or in the `route` guard, also skip when such a refusal is still queued for `id`. Then keep `answered` from marking again an id whose notice was already skipped, for example by noting the attempt. Test: make the rig behave like ssh (`FakeReply::refuse` on a host-key question queues `end_next(Err(HostKeyFailed))`). Or in the timeout test, script the end before the first `tick(+121s)` and wait until the worker reports before the second tick. Assert `told(timeout) == 1`, then run a second Connect → S4 → Cancel and assert that its `hk_cancelled` notice shows exactly once.

[minor] crates/vr-ide/src/ssh_conn/flow_err_tests.rs:982-1040 — Connect → `registry::retry` on a changed key with a kept place has no test
Scenario: the new Connect arm (actions.rs:110-112) is tested only after a HostKeyUnknown stop (:1047). In `Case::Changed` the place is kept but the test stops before Connect, and the F6 test (:1092) has no kept place. Reading the code, a changed key cannot be accepted: the retry is a new user attempt, ssh never asks about a changed key (`StrictHostKeyChecking` yes/accept-new/ask), and only an S4 Accept calls `confirm`. But the brief's failure case "a changed host key accepted by a retry" has no test of its own.
Fix: in `Case::Changed`, after the stop, run `menu(Connect)` and script `HostKeyChanged` again. Assert plans == 2, no dialog, no `confirm:`, fail `HostKeyChanged` again, and the tab is kept.

## Judged, no finding
- `hk_told` marks cannot go stale and swallow a later real notice. `HostKeyCancelled/Timeout` only come from a user attempt (`host_key_end` is set only by an S4 answer or by the registry timer on an asked key; an automatic attempt is refused in `Grants` before that). Every user attempt starts through actions.rs:106-120 (`user_started` clears the mark). Connect/Retry are not offered while the row is Busy (explorer_ssh.rs:87). Marks are keyed by id (two connections are independent). The list is deduplicated, and `forget_ended` drops ids that left the list (removed entry), so it holds at most one mark per saved connection.
- Connect → `retry` runs only for `Failed` with a live place. A removed entry has no view, so it falls through to `connect`, which returns. After a disconnect `live` is None, so nothing is retried. `retry` starts a `Started::User` attempt: no auto-accept, and an AuthFailed/HostKey stop gets only the S4 path.
- M3 with no red is acceptable: the actions check already has its own test, actions_tests.rs:476 `a_host_key_question_of_an_attempt_the_user_did_not_start_opens_no_dialog`, which a `let user = true` mutation turns red. The notes should cite that test, not only attempt_tests.
- F16 asserts only the non-jump `NeedsInput { jump: false }` and the `FR-JUMP` note (:1356). It asserts nothing about jump hosts (D-SSH2-53). F17 asserts the row + S5, no tab (D-SSH2-54).

## Files read
- .ai-dev-team/workspace/qa-artifacts/_briefs/{S2-19d-verify.txt, S2-19d.txt, common.txt}, 04_dev_S2-19d.md, 02_ui-spec-ssh2.md l.108-124, decisions.md D-SSH2-53..56, user-rules.md USER-13/21/22, capabilities.md S2-19d line
- worktree diff 95cc7096..7d4a199a (all three files); actions.rs l.95-240, 350-410, 530-660, 820-855; registry.rs l.600-680, 725-745, 860-960, 1075-1130, 1210-1300, 1375-1420, 1449-1456; commands/ssh_dialogs.rs l.210-240, 295-345, 395-420, 838-1012; commands/dialog.rs l.285-315; explorer_ssh.rs l.70-110; app.rs l.1380-1400, 1775-1782; event_loop.rs l.18, 200-216, 380-415; vr-remote ssh/master.rs l.716-800; supervisor.rs l.160-170 (grep); actions_tests.rs l.250-290, 472-495; flow_err_tests.rs l.113-272, 586-1628

## Rule check S2-19d
| Rule | Result | Evidence |
|---|---|---|
| AC-4 | fail | Cancel/Esc show one notice (flow_err_tests.rs:833); the 120 s timeout shows `hk_timeout` twice in the real tick order (finding 1) |
| AC-5 | pass | :1092 no S4, S5 [Copy Command][Close], Connect re-blocks; no accept path in the diff |
| AC-9 | pass | :1536 reload (master after helper, lock free before exec), :1601 quit order |
| SEC-S2-17 | pass | automatic HostKey stops with no dialog (:918); guard tested at actions_tests.rs:476 + attempt_tests; Enter never accepts (:899); changed-key retry has no accept path (minor gap in tests, finding 2) |
| SEC-S2-19 | pass | :1162 one secret, second prompt refused, 1 plan / 1 spawn over 50 passes; :918 AuthFailed restart 1, no loop; :1242 exactly 3 tries |
| USER-13 | pass | once-only notice and Connect→retry decided in code (actions.rs) |
| USER-21 | pass | literals only host.example, web-prod, project-a, /home/user, /bin/sh, /usr/bin/ssh, /usr/bin/vr-ide, /opt/vr-ide, OpenSSH_8.2p1 |
| USER-22 | n-a | nothing removed |
| REAL | pass | real registry, attempt worker, supervisor + Restarter, places, terminal, dialogs; fakes only ssh/askpass/keyring/connector/clock (but see finding 1: the fake master's exit timing hides a real order) |
| BASE-3 | fail | the timeout test is green in an order that hides the duplicate (finding 1); M1/M2/M4 red proofs otherwise valid |
| BASE-16 | pass | rig copied per D-SSH2-55 (deferred flow_rig.rs); retry path reuses `registry::retry` |

CHANGES_REQUESTED

## Re-check fix 1
Diff: `git -C .worktrees/s2-19d diff 7d4a199a 8f17ca06` (actions.rs, flow_err_tests.rs); notes "## Fix round 1".

- Finding 1 (major, timeout notice twice): **fixed**. `actions::tick` now takes the queued answers before routing events and `mark_told` marks the shown dialogs' refusals (actions.rs:157-166, 623-639). In the real timeout order (registry refuses in tick k, dialog times out after `actions::tick` in tick k, registry `Notice(HostKeyTimeout)` in tick k+1), the mark is set before the notice is routed and is used up in the same pass, so no mark is left. For Cancel/Esc, the mark is set in the pass the key's answer is handled and used up when the notice comes later. Answers are still handled after the events (the old order kept); the taken vector is chained with a second `take_answers`, so each answer is handled exactly once. Answers queued while routing (refusals `ask_host_key` makes for automatic or unparsed questions, and `show()` replacing a dialog via `unanswered()`) are not marked. None of them shows a notice of its own, so the registry's notice is correctly the only one. Round 0 marked the `show()` replacement and would have hidden every notice, so this is also better. The test now models ssh (`FakeReply::refuse` on a host-key question queues `HostKeyFailed`), runs tick +121 s → master exit → tick +122 s, then a second attempt Cancel → exactly one `hk_cancelled`. The developer shows it red on the round-start code (`left: 2`) and M5 red. If the worker reports later than the 100 ms `until_exit` wait, the test falls back to the easy order and still passes, so it cannot fail for the wrong reason. It just would not cover the hard order on a very slow machine.
- Finding 2 (minor, changed-key Connect → retry untested): **fixed** within D-SSH2-59. `Case::Changed` adds Connect → plans 2, no dialog, no `confirm:`, `HostKeyChanged` again. Tabs not asserted, per the leader's ruling; not raised again.
- M3 citation: done (actions_tests.rs:476).
- New issues: none.

### Rule check S2-19d (re-check)
| Rule | Result | Evidence |
|---|---|---|
| AC-4 | pass | timeout test in the real order → 1 `hk_timeout`, next attempt Cancel → 1 `hk_cancelled`; Cancel/Esc test 1 notice; M5 red |
| AC-5 | pass | unchanged + Case::Changed Connect blocks again, no accept |
| AC-9 | pass | unchanged (reload/quit order tests) |
| SEC-S2-17 | pass | Case::Changed Connect → retry: no dialog, no `confirm:`; actions_tests.rs:476; automatic HostKey case still asks nothing |
| SEC-S2-19 | pass | unchanged |
| USER-13 | pass | marking decided in code (`mark_told`) |
| USER-21 | pass | no new literals besides tags (`again`) |
| USER-22 | n-a | nothing removed |
| REAL | pass | fake ssh now exits on a host-key refusal as real ssh does |
| BASE-3 | pass | new timeout test red on round-start code, green after; M5 red |
| BASE-16 | pass | unchanged |

APPROVED
