# Review S2-10b (code + security), worktree .worktrees/s2-10b HEAD b647c08c

Scope: own work c2d2b458..2ad0a52a (1916e5a4..2ad0a52a minus the approved FR-GHOST merges), merge b647c08c's own edits (`git show --remerge-diff`), branch vs master 69e1dcd3.

## Findings

[minor] crates/vr-ide/src/ssh_conn/attempt.rs:~700 (fail_of, `Ended::Helper` arm `C::MasterGone | C::Timeout(_) | C::Ssh { .. }`): vr-ide's text is still filed as ssh's output
Scenario: the helper upload times out → `(Fail::Offline, text_details("timed out while uploading…"))`. The row shows vr-ide's own sentence under "ssh said:". That conflicts with D-SSH2-32 ("ConnState.details keeps only ssh's own stderr") and SEC-S2-20's label. There is no security impact. The behaviour predates this task, but the task's own rule now covers it.
Fix (pick one): (a) `(Fail::Offline, None)` for MasterGone/Timeout, plus ssh's stderr tail only for `C::Ssh` if it carries one. This changes one arm and one test assertion. (b) `Fail::Offline { detail }` like the other two. This touches model.rs and the S2-15/S2-19 matches. The leader decides.

[minor] crates/vr-ide/src/ssh_conn/askpass.rs:143: `host_key_name` was made `pub(crate)` "reused by the hint", but it has no caller outside askpass.rs. `changed_key_hint` builds its own form with validation, which is correct because it needs the per-part checks and quoting.
Fix: make it private again, or correct the note. No behaviour change.

[minor] crates/vr-ide/src/ssh_conn/attempt_tests.rs:673, :1313: two tests new in this task still use `assert!(w.lock_free())` right after the attempt ends. The developer's own root cause (a parallel real-ssh fork holds the CLOEXEC lock fd until its exec) applies to them just as it does to the two tests that were moved to `until`. Expect the same rare red in CI.
Fix: `w.until("lock free", |w| w.lock_free())` at both lines, with the same comment.

Note (not a finding, outside the diff): the same fork window exists in production, as the developer flagged. A connect at the instant another thread forks can see `OtherWindow`. This is for S2-11/the leader.

## Judgements asked for
(a) Oracle change: **pass, I agree.** `until("lock free")` ticks for up to 5 s and then fails the test. A lock that leaks (is never released) still turns both tests red. Neither test ever checked "lock taken". That is still covered by :417, :1397 and :1528 (`!w.lock_free()` while the attempt runs). In `secret_the_keyring_refused…`, the wait is an added precondition and drops no assertion: a leak used to fail at "grant" and now fails at "lock free". The only thing the change allows is a release delayed by under 5 s of ticks. In `server_and_helper…`, `count(end)==1` is asserted first, so the release is not deferred to a later event. The root cause is sound: `lock_id` opens with `OFlags::CLOEXEC`, and a flock belongs to the shared open file description.
(b) SEC-R1: **pass.** `registry::connect` calls `connect_options` → `InstallDir::parse` before `reg.start`, so nothing is planned or spawned. The lock is a local that is dropped on return. `ConnectOptions.install_dir: InstallDir` is type-enforced for the reconnect. Test connection runs with `opts: None` (no helper). The `a_bad_install_dir_setting_starts_nothing` test checks for no plan, no spawn, no cm dir and a free lock (M4 red). The connect.rs doc names the real check.
(c) Changed-key hint: **pass.** It is built only from the attempt's `SshNames` (`a.names`, set at `Msg::Spawned`) and checked part by part with `host_name_ok`/`v6_ok`. Otherwise it uses the saved host/port. No config text and no prompt text is used. It is text only, with no ssh-keygen spawn. An IPv6 address at port 22 now has no brackets, which matches ssh's put_host_port.
(d) Merge fallout: **pass.** The `Script` enum had only the `Ok` variant and the queue defaulted to `Ok`, so the collapse to `Ok(self.remote(1000))` is identical. The 5 caller edits only change signatures. Removing `forward_agent`/`login_tab` follows S2-4's removal of those fields, and nothing read them. MARKED rows: one per file, in path order, and the `remote/mod.rs` row is gone as on master.

Failure cases: all checked against the diff. Grants owns one-secret, kind and Default refusal, and host-key order. The registry refuses a stale attempt number, and `on_secret_question` re-checks the kind. Entry edits are deferred while an attempt runs (`set_entries` `Some(_) => {}`), so registration and grant use the same entry. A names error ends the master, checks `stopped()` and registers nothing. The token is per `AskpassQuestions::start`.

## Files read
04_dev_S2-10b.md; decisions D-SSH2-16/18/21/26/30/32; threat model SEC-S2-15..20; diffs above; attempt.rs (run, lock_id, connect_options, changed_key_hint, fail_of); registry.rs (on_question, on_secret_question, outcome, stops_automation, set_entries, connect, test); askpass.rs (Grants); remote/connect.rs (error_text, docs); remote/mod.rs:300-320; vr-remote master.rs SshNamesError; ssh/mod.rs host_name_ok; attempt_tests.rs (helpers, new tests); remote_connect_tests.rs remerge diff.

## Rule check S2-10b
| rule | status | evidence |
|---|---|---|
| AC-3 | pass | stored secret given only on `Decision::Secret(kind)` of the entry's kind; one_secret_per_attempt…, a_prompt_of_the_other_secret_kind_gets_nothing |
| AC-4 | pass | dialog only on `Decision::AskHostKey` (user-started, before any secret, once); parsed type and fingerprint only |
| AC-5 | pass | `fail_of(.., a.names.as_ref())` → hint from ssh -G names, validated; two hint tests (M2 red) |
| SEC-S2-15 | pass | `register(pid, attempt, entry, names)` after spawn; nothing is registered on a names error; per-start token test |
| SEC-S2-16 | pass | registry decides through `Grants::decide`; Default/Other/wrong kind refused; real classify test; IdentitiesOnly=yes for Key only |
| SEC-S2-17 | pass | HostKeyNotUserStarted → HostKeyUnknown; AfterSecret/Second → HostKeyCheckFailed; both stop automation |
| SEC-S2-18 | pass | hint text only; names validated, otherwise the saved fields (D-SSH2-18 revision) |
| SEC-S2-19 | pass | `secret_asked` is set even on a refusal → SecondSecret is silent; held secret dropped on rejection (existing test) |
| SEC-S2-20 | pass (minor 1) | names text carries only the `&'static str` key; HelperFailed/ServerNotSupported text is in `detail`; Offline still puts vr-ide text in details |
| BASE | pass | GHost is an alias, not a copy (BASE-16); no dead code left (Ask/ask_of/host_key_asked/forward_agent gone) |
| USER-21 | pass | no other project, host or account named in the diff |
| USER-22 | pass | no Ask/ask_of/Script/login_tab stub or mention left (grep) |

APPROVED

## Re-check fix round 1 (31f34cbb)
Scope: `git diff b647c08c 31f34cbb` (attempt.rs, attempt_tests.rs, askpass.rs, place_audit_tests.rs); notes "## Fix round 1"; f1_red.log.

Earlier findings:
1. fail_of Offline details: **fixed** (D-SSH2-38 a). `C::Ssh { tail, .. }` → `details(tail)` (ssh's sanitized stderr, ≤ 512 B); `MasterGone | Timeout` → `None`. Test helper_end_after_the_login_keeps_only_ssh_s_words covers all 4 shapes (R1 red).
2. host_key_name: **fixed**, private.
3. lock asserts: **fixed at the root**, not by waits (below). The waits after stop/cancel stay, correctly: there the worker drops the lock after the state settles.

Unlock-on-drop (`impl Drop for IdLock { flock(LOCK_UN) }`), judged:
- Correctness: a flock lock belongs to the open file description. LOCK_UN on our fd releases it for every copy, including a forked child's copy between its fork and its exec. The close follows (OwnedFd's own drop). So the release is now synchronous with the drop, as the code always assumed. It does not change *when* any IdLock is dropped.
- Every exit path: an early return or a `?` drops the local; `end_on_worker` drops it on the worker thread after the end; on a panic, unwinding runs Drop; under abort, process exit frees it. The forked child itself never runs Drop: it execs or `_exit`s. No `mem::forget`, `try_clone` or dup of the lock fd exists in production (grep).
- Another holder in this process: impossible. Each `lock_id` opens a new description, and flock conflicts between descriptions even within one process. So at most one IdLock per id exists (the second gets WOULDBLOCK → OtherWindow), and LOCK_UN touches only the dropping lock's own description. The `lock_free` test probe holds a lock only when the id is free. No production fork-without-exec exists (grep: only a Python `os.fork` in a vr-term test).
- PausedFork is sound. `pre_exec` forces the fork path and makes only one write and one read in the child. Its Drop sends "go" and joins, also on unwind. If the spawn fails, the thread's panic drops the closure, which holds `ready_w`, so `read_exact` gets EOF and the test cannot hang.
- Oracles: R2 (leaked dup, no unlock) turns 18 tests red, including every `lock_free` check after an attempt and both formerly-waiting tests (:1055, :1428). R3 (flock never taken) turns 5 "held" checks red (:417, :523, :580, :1519, :1650). R1 (pre-fix code) turns both new fork tests red. So the restored direct asserts catch both a leaked lock and a lock that is never taken, and the 10/10 whole-set runs show the fork flake is gone without waits. This is stronger than the round-0 waits I had accepted.
- place_audit row 7→8: the new `// place: local-state` marks the unlock call. It is declared and correct.

No new findings.

| rule | status | evidence |
|---|---|---|
| AC-3 | pass | grant path unchanged; a reconnect is no longer refused by a fork (a_connect_is_not_refused_while_another_thread_forks) |
| AC-4 | pass | unchanged |
| AC-5 | pass | unchanged |
| SEC-S2-15 | pass | unchanged |
| SEC-S2-16 | pass | unchanged |
| SEC-S2-17 | pass | unchanged |
| SEC-S2-18 | pass | unchanged |
| SEC-S2-19 | pass | per-id lock still excludes (R3 red); a dropped lock is free at once (R1/R2 red) |
| SEC-S2-20 | pass | "ssh said:" holds only ssh's stderr tail or nothing (helper_end_after_the_login_keeps_only_ssh_s_words) |
| BASE | pass | no new state; test helper cleans up on panic; red proofs restored (cmp) |
| USER-21 | pass | no other project/host/account named |
| USER-22 | pass | no stub or mention of removed waits/names |

APPROVED
