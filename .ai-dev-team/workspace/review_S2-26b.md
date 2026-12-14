# Review S2-26b (code + security) — D-SSH2-63 auto-reconnect jump flag

Diff: `git -C .worktrees/s2-26b diff 2b24769e..7e79746` (one commit, 7e79746). Notes: `04_dev_S2-26b.md`.

## Findings

[minor] .ai-dev-team/workspace/04_dev_S2-26b.md (step 4, Failure cases) — red-first evidence cites files and a test that do not exist
Scenario: step 4 cites `qa-artifacts/S2-26b/red.log` and `red2.log`; neither is in `qa-artifacts/S2-26b/` (only green-*, guard, m1..m4, remote_guard, backup, target). Failure case 2 names `lifecycle_tests.rs::a_drop_whose_restart_meets_a_jump_host_shows_the_jump_text`; the test is `flow_err_tests.rs::an_automatic_reconnect_meeting_a_jump_hosts_prompt_shows_the_jump_text` (the Deviations section says so). The red itself is still shown: m3.log (puts back the old `Refusal::JumpHost => NeedsInput{jump:false}` line) and m2.log (puts back the old `jump: false` mapping) fail all 4 new behaviour tests for the right reason, and m1/m4 make the two guard tests fail.
Fix: in step 4, point to m2.log/m3.log as the red evidence (or remove the red.log/red2.log names), and fix the test name in Failure cases.

No blocker or major findings. Checked and clean:
- Where the flag comes from (SEC-S2-16): only `Refusal::JumpHost` sets `jump: true`, and `Grants::decide` (askpass.rs:419) returns it only for `PromptClass::JumpHost`. askpass sets that class at askpass.rs:807-830 from the parent tree under the master pid. The prompt text is never read. Every other NeedsInput producer in connector.rs (lines 254, 258, 277, 297) is `jump: false`.
- No secret goes to a jump prompt: `decide` returns `Refuse` before `give_secret`, and the new restart test asserts there is no `secret:` line.
- Parity with registry.rs `on_question` (lines 734-740, 767-775): the clear has the same position (after the attempt check, before `decide`), the same condition, and maps each Refusal to the same verdict. The clear removes only `NeedsInput{jump:true}`, so a host-key, keyring or Other verdict is never dropped. The answer thread is the only writer, so there is no lost update between the clear and `set`. The verdict is still recorded before `refuse()`.
- Other matches in the worktree: in vr-remote, supervisor.rs never builds NeedsInput; it passes `Login(stop)` through, and the reconnect.rs stop list covers both flag values. lifecycle.rs `login_fail` keeps the flag. Every IDE match on `Fail::NeedsInput` (ssh_dialogs.rs:569-570, ssh_form.rs:843, explorer_ssh.rs:95/236, actions.rs:513/632) already handled `{ jump }`. `LoginStop` stays `Copy` and is not serialized anywhere.

## Files read
| File | Status |
|---|---|
| crates/vr-remote/src/remote.rs | read |
| crates/vr-remote/tests/reconnect.rs | read |
| crates/vr-ide/src/ssh_conn/connector.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle_tests.rs | read |
| crates/vr-ide/src/ssh_conn/flow_err_tests.rs | read |

Followed outside the diff: registry.rs `on_question`/`set_verdict`, askpass.rs `Grants::decide` and the JumpHost classification lines, supervisor.rs LoginStop sites, the NeedsInput match sites listed above.

## Rule check S2-26b
| Rule | Result | Evidence |
|---|---|---|
| AC-5 | pass | `LoginStop::HostKeyChanged` → `Fail::HostKeyChanged{hint}` unchanged (lifecycle.rs:434); the diff does not touch the HostKeyChanged mapping or supervisor.rs:165 |
| AC-9 | pass | the diff does not touch `restart()`, the supervisor loop, Masters, disconnect or tab code; only `answer()`, `Answers` doc and `login_fail` changed |
| SEC-S2-15 | pass | askpass.rs and attempt.rs are not in the diff; who may answer is still the socket + ppid check; JumpHost class still comes from askpass.rs:807-830 (parent tree under the master) |
| SEC-S2-16 | pass | flag only from `PromptClass::JumpHost` → `Refusal::JumpHost` (askpass.rs:419, connector.rs:256); no secret path for it; M4 (m4.log) shows a master's own `Other` prompt cannot set it; the master's own prompt clears a jump verdict exactly like registry.rs:736-740 (M1 red in m1.log) |
| BASE-3 | pass | m1..m4.log exist and fit: M2/M3 (old behaviour put back) fail the 4 new behaviour tests with `jump:false` vs `jump:true` / AuthFailed; M1, M4 fail the guard tests. The cited red.log/red2.log are missing (minor finding above) |
| BASE-16 | pass | no new i18n key; the Details body is `ssh_conn.jump_body` (the flow test compares it with `t("ssh_conn.jump_body")`); `Fail::NeedsInput{jump}` reused; the jump-clear guard repeats the 4-line registry.rs rule on a different verdict type (`LoginStop` in a Mutex vs `(Fail, details)`), same as the Refusal→verdict mapping that already existed in both files; the restart test pins it, and FR-JUMP tests pin the registry copy |
| BASE-32 | pass | D-SSH2-63: the auto-reconnect jump prompt now gives `NeedsInput{jump:true}` and shows the jump text; D-SSH2-64: generic jump Details text reused, no second classifier on prompt text; D-SSH2-53 (FR-JUMP): the same `PromptClass::JumpHost` → `NeedsInput{jump:true}` classification, extended to the restart; D-SSH2-70: scope matches the S2-26b row (vr-remote LoginStop + connector/lifecycle + tests), nothing from 26c/26d/26e |
| USER-13 | pass | code decides the flag from the askpass process tree; no model or user judgement in the path |
| USER-21 | pass | ## Private terms of local.md (8 terms) grepped on the added diff lines and the notes: 0 matches |

APPROVED S2-26b
