# Review CI2 — helper environment check in the SSH canary sweep

Diff: `git diff master...team/ci2` = commit 967a0277, one test file. Skills loaded: `ai-dev-team:code-review-checklist`, `ai-dev-team:security-review-checklist`. Code and security in one pass. No suite was run by the reviewer; the experiments below ran in a detached copy (removed; logs in `qa-artifacts/CI2/review/`).

## Files read
| File | Read |
|---|---|
| crates/vr-ide/tests/ssh_e2e.rs | read: whole diff, the sampler (255-845), the sweep (1340-1600), `sampler_bookkeeping` |

Followed from the diff: crates/vr-server/src/pty.rs 415-471, crates/vr-server/src/main.rs 100-163, spawn sites of crates/vr-server/src, `read_once` in crates/vr-core/src/testutil.rs, `proc_of` and the sshd start in crates/vr-remote/tests/common/mod.rs, `ASKPASS_ENV` in crates/vr-remote/src/ssh/argv.rs.

## Oracle agreement
**I agree. The relaxed condition still catches every defect class the check was added for, and it may be merged.**

Is the cause right?
- The mechanism is proven locally: trace `before-gap-inst/1-21.log` shows a child of the helper found with the helper's command line, then `-bash` at the read, never found again. `pty.rs` is the only place where the helper's shipped code starts a program, and it uses `pre_exec`, so it forks.
- For the CI process it is an inference: the CI log has 4 helpers instead of 3 and one command line, but no parent pid. This does not weaken the result. A real helper is a child of the sshd session, not of a helper, so if the CI process was one, the new check stays red. The change cannot hide that explanation.

What could now pass:
- **Environment changed between fork and exec**: `environ` shows the memory set at the last exec, so before its exec the fork shows the helper's own. What the shell is given shows only after the exec. The old check did not require that read either (an unread `Server` sample was never a problem). Now the bytes of a crossed read are checked, which is stricter.
- **Second real helper started by a helper**: no product code does this. If added, a living one is read by the next scan, which clears `passed`. Only one that ends before any read is excused.
- **Pid reuse**: samples are keyed by pid and start time, and bytes of another process are dropped. The parent is matched by pid only; to matter, a dead helper's pid would have to be reused by a process that starts the same helper command line.
- **Parent refused, not read**: the parent's own rule accepts a refusal, so the fork is held to the same standard. The helper's environment is still checked through its launch shell, which passes it on by exec (mutants `canary-env` and `askpass-env` red).
- **Transient read failure on a live process**: sets `passed` only until the next find, which reads again. It can excuse only a helper's child, never a real helper.
- **Bytes the read gave but the code drops**: none for the same process. Only bytes of another process are dropped.

False alarms from bytes read across an exec: none found.
- The environment is read after the command line, so the bytes belong to that program or a later one. A master's askpass child is allowed the variables under both kinds. Other ssh calls have them removed, and the sshd starts from a cleared environment. The sweep uses no `ProxyCommand` or jump host.
- Experiment: a pause before the environment read of every kind, 20 runs each at 0.3, 1 and 2.5 ms. **0 of 60 failed**, with 540 samples holding crossed bytes (Helper, Server, Ssh and Askpass).

Limit: a helper's shell that ends within milliseconds with no bytes returned goes unseen. The old check never examined it either; it only turned red by accident.

## Findings
No blocker, no major.

[minor] crates/vr-ide/tests/ssh_e2e.rs:738 — one clause of the excuse has no test
Scenario: removing `s.cmdlines.last() == h.cmdlines.last()` from `passing_fork` leaves all 6 `sampler_bookkeeping::a_` tests green (`review/m-cmdline.log`). A later edit could then excuse a helper's child that runs `vr-server` with other arguments. No product code starts one today. The notes' self-review line "every new condition has a mutant that turns a test red" does not hold for this clause.
Fix: in `a_helper_never_read_is_reported`, record `helper` with `helper.cmd`, then `other` with `b"vr-server\0--other\0"` and parent `helper.proc.pid`; assert `never(&seen) == 1`.

[minor] crates/vr-ide/tests/ssh_e2e.rs:561 — the pid reuse filter has no test, and the notes say none is possible
Scenario: removing `now.is_none_or(|p| p == s.proc)` leaves the same tests green (`review/m-pid.log`). Without the filter, another process's environment would be reported as this sample's: a false alarm, not a missed leak.
Fix: no real reuse is needed. Record a `Kid` started with `LEAK=<canary>` under `Proc { pid, start: start + 1 }` and assert that `crossed` is empty.

Both are test additions; the code under review is right in both places. The three new tests prove what their names say. They judge fixed process states after a bounded wait, so load does not change the outcome unless a test stalls for about 30 s, the lifetime of its `sleep` children.

## Rule check CI2
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | one file, every hunk serves the sampler fix |
| BASE-2 | pass | no contract touched |
| BASE-6 | pass | added comments are English, at most 3 lines, no history |
| BASE-7 | pass | `rule-checks.sh commits master`: ok; author as the project sets, no AI trailer |
| BASE-8 | pass | no manifest or lockfile in the diff |
| BASE-9 | pass | the secret check keeps its reach, see Oracle agreement |
| BASE-16 | pass | `read_once`, `proc_of`, `wait_for`, `program` reused; `Kid` is new and nothing existing gives identity plus command line |
| BASE-21 | pass | only the test's fixed canaries in the code and in the logs read |
| BASE-25 | pass | `guard.log`: clippy of the workspace finished clean |
| BASE-32 | pass | the brief lists no decision for this file; the oracle question is answered above |
| BASE-37 | pass | `.rc` files counted: before-gap 7 of 60 red, after-gap 0 of 100, after 0 of 60, after-slot 0 of 50 |
| BASE-38 | pass | no formatting-only hunk |
| BASE-42 | pass | no parallelism, timeout or retry changed |
| BASE-46 | pass | the worktree's HEAD is 967a0277 with no uncommitted change to the file |
| BASE-56 | pass | two fields and one closure, no option |
| SEC-S2-28 | pass | canary check covers command lines, latest environments and now crossed bytes |
| SEC-S2-12 | pass | askpass variables still allowed only for a master and its askpass child, also in crossed bytes |
| USER-21 | pass | diff, commit message and notes name no other project, customer, host or account |
| USER-22 | pass | nothing was removed, no stub left |
| USER-24 | pass | cause fixed, no retry or tolerance raised; full CI command on this commit: 4155 passed, 0 failed, and remote_guard 36 passed, 0 failed (`full-test.log`, `full-guard.log`) |

APPROVED CI2

## Re-check CI2P (quick pass 1)
Diff: `git diff team/ci2..team/ci2p` = commit 18654b77, 22 added lines in `sampler_bookkeeping`, nothing removed. Read only, no command run on the code.

- **Finding 1 (parent's command line): closed.** The new case meets every other condition of `passing_fork`: past its program, a single command line, a parent that is a read helper. Only the command line clause keeps it reported. `red-cmdline.log`: without the clause this case alone fails (left 0, right 1), 7 others pass.
- **Finding 2 (pid reuse filter): closed.** The sample has the live pid with another start time, so the read returns bytes and only the filter drops them. `red-pid.log`: without the filter this test alone fails, on `crossed.is_empty()`, 7 others pass.
- **Timing: none added.** Both judge fixed process states after the bounded wait in `Kid::start`, which also waits for a non-empty environment. As in the tests beside them, only a stall of about 30 s (the life of `sleep`) could matter.
- **Nothing else changed.** The sampler and `sample_problems` are untouched, so the oracle agreement above stands. The red runs used the file before rustfmt; the committed file differs from it only in how one `assert_eq!` is wrapped.

### Files read
| File | Read |
|---|---|
| crates/vr-ide/tests/ssh_e2e.rs | read: whole diff |

### Rule check CI2P
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | only the two asked tests |
| BASE-6 | pass | one added comment line, English, no history |
| BASE-7 | pass | imperative message, project author, no AI trailer |
| BASE-16 | pass | `Kid`, `record_helper` and `never` reused |
| BASE-56 | pass | no new helper or option |
| SEC-S2-28 | pass | check unchanged, both clauses now guarded |
| SEC-S2-12 | pass | check unchanged |
| USER-21 | pass | diff, message and notes name nothing private |

APPROVED CI2P
