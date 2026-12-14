# Review S2-25: canary e2e on a real sshd

Diff: `git -C .worktrees/s2-25 diff 002706bf 15512eac`. The diff adds `crates/vr-ide/tests/ssh_e2e.rs` (new) and a real-sshd section to `crates/vr-remote/tests/common/mod.rs`. I did not run any test suite (COST-2).

## Findings

[major] crates/vr-ide/tests/ssh_e2e.rs:1362-1381 — SEC-S2-22: the kill -9 test only covers the askpass-socket fallback, not PDEATHSIG
Scenario: the test kills vr-ide only while the master waits on the host key question, so a live askpass child is always present. In that state the askpass gets EOF on vr-ide's socket and ssh aborts whether or not PDEATHSIG is set. The dev's own red proof R1/M4 removed `PR_SET_PDEATHSIG` and the test stayed green. A master that is already Connected has no askpass child, so PDEATHSIG is the only thing that ends it. The test never kills vr-ide in that state. An orphaned, authenticated master after `kill -9` of the real binary would therefore go unseen. `master.rs::master_ends_when_its_parent_process_is_killed` covers the library with a fake ssh, but it does not cover vr-ide's own spawn path (forking thread, reconnect path). The decoy red proof (R2) shows the detector works. It does not prove the clean-up mechanism.
Fix: add a second phase, or a second test, that starts with a known host key (`sshd.trust()`) and key auth (no askpass). Wait until the row shows connected, or until a master exists with no askpass descendant. Then `kill -9` vr-ide and assert the master is gone within 2 s. Red-prove it with M4: it must fail without PDEATHSIG.

[major] crates/vr-ide/tests/ssh_e2e.rs:407-411, 947-959 — SEC-S2-28 / SEC-S2-12: unreadable environ counts as a pass, and the askpass rule is wrong
Scenario:
1. The askpass (`askpass_child.rs:57` `harden`) and the helper both make themselves non-dumpable, so `/proc/<pid>/environ` returns EACCES. Their environment is therefore never canary-checked, and `environ: None` passes silently.
2. No assertion sets a floor on readable environments. A sampler bug that leaves every `environ` as `None` would still pass. The 11 of 23 readable figure is only printed.
3. When the sampler reads an askpass in its first moments after exec, before `harden()` runs, the read succeeds. The askpass legitimately carries `VR_IDE_ASKPASS_SOCK` and `VR_IDE_ASKPASS_TOKEN`: it reads them at `askpass_child.rs:28,36`, inherited from the master. Line 957 then fails with "Askpass has askpass variables" even though the product is correct. This is a timing-dependent false RED.
Fix:
- Exempt `Kind::Askpass` from the askpass-variable rule, and keep its canary check.
- Assert that every `Kind::Master` sample has `Some(environ)`. The askpass environment is the master's environment inherited at exec, so this covers it.
- For an unreadable sample, record why: `PermissionDenied` means non-dumpable, and the test should assert that for askpass and helper; `NotFound` means the process is gone.
- For the helper, also sample its parent session shell's environ, which is dumpable.
- Assert a minimum number of readable environments.

[major] crates/vr-ide/tests/ssh_e2e.rs:961-979 — SEC-S2-28: session.toml is never written, so this surface is never checked
Scenario: the in-process window has no session keeper. `session::save_now` returns early (`session.rs:968`), so the sweep never writes `session.toml`, which the requirement names. The "no canary in state" check passes without ever looking at the session.
Fix: at two points, serialize `vr_ide::session::snapshot(&w.app)` (or its `Debug`) and canary-check it. The first point is while the add form holds the password, before Save. The second is while connected. Alternatively, attach a saving keeper to the state folder and `session::flush` it before the file sweep.

[minor] crates/vr-ide/tests/ssh_e2e.rs:392-411 — the sampler keeps the kind and cmdline from its first sighting
Scenario: ssh forks a child before it execs the askpass. If the sampler first sees that child before the exec, it records it as `Master` with the master's cmdline. After the exec the process identity (pid, start time) is unchanged, so the askpass's own cmdline is never scanned. The same effect can inflate `count(Kind::Master) >= 4`.
Fix: re-read the cmdline on every scan, keep every distinct cmdline per process, and classify from the latest one.

[minor] crates/vr-ide/tests/ssh_e2e.rs:934 — the askpass floor is `>= 1`, but the run has 5 prompts
Scenario: the run raises 5 prompts (Test host key plus password, restart, reconnect, key passphrase). If the sampler missed 4 of the 5 askpass processes, the test would still pass.
Fix: assert `count(Kind::Askpass) >= 5`, or one askpass per answered question.

[minor] crates/vr-remote/tests/common/mod.rs:817 vs :912 — `sshd_missing` checks for `ssh` on PATH, but the wrapper execs `/usr/bin/ssh`
Scenario: on a machine where ssh is installed only outside `/usr/bin`, the guard passes and the wrapper's exec then fails. The test does not pass silently; it fails with a misleading cause.
Fix: resolve ssh once (from PATH, or the same way `find_ssh` does), check it, and write that absolute path into the wrapper.

[minor] crates/vr-ide/tests/ssh_e2e.rs:893-908, 936-946 — AC-9 order: tab closing is not checked
Scenario: the test checks that the helper's last sample is no later than the master's, but not that the SSH terminal tabs close first.
Fix: before Disconnect, assert the SSH tab count; after it, assert zero tabs for that connection, recorded before the helper's last scan.

[minor] crates/vr-remote/tests/common/mod.rs:731-1026 — BASE-16: `RealSshd` duplicates the local `Sshd` in `e2e_sshd.rs:85`
Scenario: there are now two real-sshd harnesses. The brief allowed only additive changes, so this is not a defect of this task.
Fix: as a follow-up, move `e2e_sshd.rs` onto `common::RealSshd`.

The remaining review questions pass:
- **(c) Forced panic:** the test uses the product hook (`install_hook_for`) and checks that it ran (recovery copy written).
- **(e) Missing sshd or ssh:** every real-sshd case fails unless `VR_REMOTE_E2E_SKIP=1` (R4).
- **(f) Host keys:** an unknown host key asks with host and fingerprint, Cancel writes nothing, and a changed key gives `HostKeyChanged` with known_hosts byte-equal before and after.
- **(g) No real host, user, path or ~/.ssh read:** the wrapper uses `-F`, `IdentitiesOnly`, `IdentityAgent none` and a temp known_hosts; the login name is read at run time.
- **(b) Test seams:** the overrides replace only the ssh path, the askpass exe and the helper dir. The kill test runs the product's own `find_ssh` and `askpass_exe`, so no product path the threat model requires is skipped.

## Files read
- crates/vr-ide/tests/ssh_e2e.rs (whole, new)
- crates/vr-remote/tests/common/mod.rs (diff section, plus `cannot_run`, `built`, `procs_under`, `Proc`, `client_log`/`Capture`)
- crates/vr-ide/src/ssh_conn/attempt.rs:197-275 (`Backend`, `MasterBackend::plan`)
- crates/vr-ide/src/ssh_conn/askpass_child.rs:1-62
- crates/vr-ide/src/session.rs:960-990
- crates/vr-remote/src/ssh/process.rs (grep PDEATHSIG), crates/vr-remote/tests/master.rs:1438-1460
- spec AC-3/4/5/9, threat model SEC-S2-12/22/27/28, 04_dev_S2-25.md, briefs

## Rule check S2-25
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass | ssh_e2e.rs:859-860 restart, then `connect_quietly` (asserts no question on every pass); key entry 888-890 |
| AC-4 | pass | :831-851 and :1155-1197: question shows the fingerprint and 127.0.0.1; Cancel leaves known_hosts empty; Accept makes `sshd.known()` true |
| AC-5 | pass | :1201-1230: `Fail::HostKeyChanged` with the `ssh-keygen -R` hint, no question, known_hosts byte-equal, no master left |
| AC-9 | pass | :893-908, :941-946: helper ends no later than the master, nothing left (tab order untested: minor) |
| SEC-S2-12 | fail | F2: askpass and helper environ never read; the askpass-variable rule is wrong for askpass (spurious RED) |
| SEC-S2-22 | fail | F1: only the askpass-fallback state is killed; PDEATHSIG unproven at the vr-ide level (M4 stayed green) |
| SEC-S2-27 | pass | :1097-1124: every `.snap` under crates/ grepped for `CANARY-`, floor of more than 10 files |
| SEC-S2-28 | fail | F2 (environ coverage), F3 (session.toml never written); log, panic, files, Debug and cmdline parts pass |
| USER-21 | pass | diff grep: only canaries, neutral names and 127.0.0.1; login name via `id -un` at run time |
| REAL | pass | real `/usr/sbin/sshd`, real OpenSSH client, master, askpass, helper and built `vr-ide --tui` |
| BASE-3 | pass | red proofs R1-R4 documented; M4 non-red honestly reported (see F1) |
| BASE-16 | pass | common helpers, S2-1 shim and vr-term reused; duplicate of e2e_sshd.rs `Sshd` is a minor follow-up |

CHANGES_REQUESTED

## Re-check 1

Diff: `git -C .worktrees/s2-25 diff 15512eac e6dd85cd` (ssh_e2e.rs, common/mod.rs). I read only this round's diff and the callees it touches (`scan_under`, `descendants`, `RealSshd::drop`, `argv.rs` ASKPASS_ENV). I ran no suites.

### Round-0 findings
- F1 (SEC-S2-22): **fixed**. `kill_9_case(.., connected=true)` (ssh_e2e.rs:1624-1790) trusts the host key and uses key auth. It waits for a master, a running helper and no askpass child (asserted again before the kill). It tracks the processes by pid and start time, so reparenting cannot hide them. Red A (no PDEATHSIG) turns it red.
- F2 (SEC-S2-12/28): **fixed**. `Env::{Unread,Read,Denied}` plus `odd` (ssh_e2e.rs:455-480). Askpass is exempt from the variable rule but canary-checked. Every primary master must be `Read`. The helper and any askpass seen twice must have been tried. The launch shell (the helper's environment) is sampled as `Server`. There are floors on the number of environments read (:541-640). Reds A and B cover these.
- F3 (SEC-S2-28): **fixed**. A session keeper runs in `window()` (:719-722). `session_clean` calls `save_now` and `flush`, reads `session.toml` (it fails if the file is missing) and checks `snapshot()`. It runs while the add form holds the typed password (:1129) and with both connections up (:1194, which also asserts that both ids are in the file). Reds D and E cover it.
- minor 1: **fixed**. The cmdline is re-read on every scan and the process reclassified (:526-531). Covered by `sampler_follows_an_exec_from_master_to_askpass`.
- minor 2: **fixed** as `== 5`, but see the new minor below.
- minor 3: **fixed**. `system_ssh()` is used by both the guard and the wrapper (common/mod.rs:807-835, :923).
- minor 4: **fixed**. The order is checked on every pass, processes before tabs (:1236-1259), and the end state is 0 tabs. Red C covers it.
- minor 5: declared follow-up.

### New findings

[major] crates/vr-ide/tests/ssh_e2e.rs:1210, 1260-1268 (via `our_procs`/`tree`, :377-435) — AC-9: a helper that outlives its sshd session is no longer seen as left over
Scenario: round 0 checked "nothing left" over the whole of `/proc`, matching the helper by its installed path under `sshd.home`. Now `helpers_of` and the final `our_procs(&[sshd.pid()])` walk only the test's own process tree. Take a helper that does not exit when its master goes. When the sshd session process exits, the helper is reparented to init or the user's subreaper and leaves the tree. Then `one_each` (srv-b's helper "ended") passes, the final "no … helper or server process left" passes, and `RealSshd::drop` → `reap(&self.dir)` (common/mod.rs:860) kills the orphan silently. So the orphaned-helper defect class goes green. srv-a's own helper is still covered by the identity-based `live(helper)`; srv-b's helper and any helper descendant are not. The same tree walk also limits the canary sampler. On the client side this is unchanged from round 0, and the server holds no secret, so this finding is about the leftover check.
Fix: in the `one_each` helper count and in the final wait, add `common::procs_under(&sshd.dir).is_empty()`. That check scans all of `/proc` by argv0 or cwd, so it catches an orphaned helper and the shells whose cwd is `home`. Also add `common::procs_under(&w.state)` to the sampler's per-scan set, every ssh child has cwd = state (`argv.rs` `cwd`). Red-prove it with a helper mutant that ignores the closing of its stdin.

[minor] crates/vr-ide/tests/ssh_e2e.rs:599 — the exact askpass count `== 5` can flake under load
Scenario: 3 of the 5 askpass children (restart, reconnect, key) are answered from the keyring at once and live only a few ms. The scan period is about 3 ms (≈2 ms walk + 1 ms sleep). Round-1 red r1-test2 already missed one at a 12 ms period. Under several concurrent run-heavy builds, a starved sampler thread misses one, and the result is a false RED with no product defect. It is never a false green.
Fix: require `== 5` only for questions the test answers through the UI (they live until answered). For the questions answered from the keyring, cross-check the count with the product's askpass trace events in the captured log, and require the samples to be `>= 1`.

## Rule check S2-25 (re-check 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass | unchanged; restart now also saves and restores the session (:764-780) |
| AC-4 | pass | unchanged |
| AC-5 | pass | unchanged |
| AC-9 | fail | order and tabs fixed (:1236-1268, red C); the leftover check misses an orphaned helper (new major) |
| SEC-S2-12 | pass | askpass variables allowed only in Master/Askpass; Server and other ssh checked (:563-567); sshd started with a cleared environment; red A |
| SEC-S2-22 | pass | connected kill case; red A without PDEATHSIG |
| SEC-S2-27 | pass | unchanged |
| SEC-S2-28 | pass | session.toml at the form and while connected (reds D, E); environment read rules and floors (red B); cmdline of every exec |
| REAL | pass | real sshd, ssh, askpass, helper, built `vr-ide --tui`, product session keeper |
| USER-21 | pass | grep of the round diff: no host, user or home path; ssh from PATH at run time |
| BASE-3 | pass | reds A–E documented with cp+cmp restore; 8/8 green, clippy and fmt exit 0 in the notes |
| BASE-51 | pass | every new check has a mutant red; the orphan class has none, see the major |

CHANGES_REQUESTED

## Re-check 2

Diff: `git -C .worktrees/s2-25 diff e6dd85cd 40ab3b81` (ssh_e2e.rs only). I also read the callees it touches: `scan_under`, `procs_under_ids`, `reap`, `RealSshd::start`/`drop` (common/mod.rs) and `vr-server` pty `fchdir`. I ran no suites. Shared `dist/server` (the worktree's `dist` links to the main repo's) cmp-equal to `qa-artifacts/S2-25/backup/dist-server`; the manifest sha256 matches both binaries.

### Earlier findings
- R1 (AC-9 orphaned helper): **fixed**. `helpers_of` (:1210) and the final `left()` (:1404) scan all of `/proc` by folder. The helper is not dumpable, so it is matched by argv0 under `sshd.dir`. A fork keeps argv0, and a chdir does not change it. If the launch path were relative or outside `sshd.dir`, `helpers_of` would return 0 and `one_each` would go red, never green. Terminal shells are `fchdir`ed into the workspace under `home`, so an orphaned shell is caught by its cwd. Red A proves it with a fork-and-orphan mutant: the e6dd85cd file stays green, this round's file goes red. A shell that both orphans and chdirs out of the folder would escape both rules, but the test flow cannot reach that.
- R2 (askpass `== 5`): **fixed**. `NotedQuestions` counts at vr-ide's askpass server, and the test asserts that count is 5. Only askpass children reach that socket, so a secret passed another way drops the count (red C). The samples must fall in `held+1..=questions` (2..=5). The held host-key child is waited for explicitly (red B). The upper bound rules out extra children. A keyring-answered child that is missed can no longer turn the test red.
- Unrequested `wait_for` on keyring `holds` (:1296, :1434): the check can still fail. A secret that is never stored, or never deleted, times out after `T` and the assert fires. The only thing given up is that the delete must be synchronous, and no AC asks for that (`lifecycle::remove` deletes on a worker).

### New findings

[minor] crates/vr-ide/tests/ssh_e2e.rs:621, 1477 — the machine-scan numbering lets a shell that ends just after the helper pass the "shell outlived helper" check
Scenario: after the helper (a subreaper) exits, its shells move out of the tree, so from then on only the machine thread sees them. That thread labels a find with `scans` as it was before the whole `/proc` walk started, which can lag by several tree scans under load. A pty shell killed by SIGHUP a few ms after the helper's exit is recorded with `last_scan <= helper_last`, so the check passes. This is the realistic defect, and before this round the check could not see it at all, so the round makes nothing worse. The tab-vs-helper order (`check`, :1375) is identity-based and not affected.
Fix: in `procs_in`, read `scans` per find right after reading its cmdline. Flag `last_scan > helper_last + 1`: a find labelled H+2 was read after scan H+1 had already seen the helper gone, so the check cannot go red falsely.

[minor] crates/vr-ide/tests/ssh_e2e.rs:549-556 — `record` throws away a stale find even when its cmdline was never recorded
Scenario: a process runs A and then execs B. One thread records B first, and the other thread's earlier read of A arrives afterwards. A is dropped, so the canary check never sees A. This also applies to tree finds, which were never dropped in round 1. The race is narrow, and A is usually a fork copy of an argv that is already checked.
Fix: when `f.cmd` is not in `cmdlines`, insert it before the last entry instead of returning.

Note (process, no code impact): red A copied the mutant into the shared `dist/server` and restored it afterwards. Any other agent that built `vr-remote` in that window embedded the mutant's hash. `VR_SERVER_DIST` pointed at `mutant-dist` keeps such reds out of the shared tree.

## Rule check S2-25 (re-check 2)
| Rule | Status | Evidence |
|---|---|---|
| AC-3 | pass | keyring save now waited for before restart (:1296); restart prompts nothing |
| AC-4 | pass | unchanged |
| AC-5 | pass | unchanged |
| AC-9 | pass | orphan-aware `helpers_of` / `left()` (red A); tab order identity-based; shell-order window see minor 1 |
| SEC-S2-12 | pass | machine-scanned server/client samples go through the same environ rules |
| SEC-S2-22 | pass | unchanged; `helpers_of` in the kill case is now machine-wide (stricter) |
| SEC-S2-27 | pass | unchanged |
| SEC-S2-28 | pass | orphans canary-sampled (red A sampler log: "3 only outside the tree"); questions counted at the server (red C) |
| USER-21 | pass | round diff: no host, user or home path |
| REAL | pass | real sshd, ssh, askpass, vr-server; product `Questions` wrapped, not replaced |
| BASE-3 | pass | 3x green 8/8 (one under concurrent heavy builds), clippy and fmt exit 0 in the notes |
| BASE-16 | pass | reuses `common::procs_under_ids`, `wait_for`, `MasterBackend.questions` |
| BASE-38 | pass | no product code changed |
| BASE-51 | pass | reds A (orphan mutant; the old file stays green), B, C; cp+cmp restores; dist cmp-verified by me |
| COST-26 | pass | only ssh_e2e.rs changed |

APPROVED

## Quick pass 1 re-check

Diff: `git -C .worktrees/s2-25 diff 40ab3b81 df476adf` (ssh_e2e.rs only), plus the notes' "## Quick pass 1". I ran no suites.

### Re-check 2 minors
- m1 (shell-order false pass): **fixed**. Each machine find is now labelled with the scan count read right after its cmdline (:515), not with the count from before the whole `/proc` walk. `outlived(last, h) = last > h + 1` (:601) is used at :1495.
  - Proof: when there is no gap between the read and the label, scan `n` started before the shell was read alive. So `n >= H+2` means scan H+1 had already seen the helper gone when the shell was read alive. A shell that outlives its helper by more than about one tree scan (~3 ms) now goes red.
  - The tree walk keeps its own pre-read numbering (`scan: None`), so its labels do not change.
  - Red: the `h+1`→`h` mutant fails `a_shell_outlives_its_helper_only_past_one_scan`.
- m2 (stale cmdline dropped): **fixed**. A stale find whose cmdline was never recorded is inserted before the latest one (:562-565).
  - `cmdlines` is never empty at that point, because every sample is created with a push, so `len() - 1` is safe.
  - `read_env`'s comparison with `last()` (:533) and the exec test's `len() == 2` (:811) are unaffected: only a cmdline not yet held is inserted, and kind, env and `last_scan` are untouched.
  - Red: insert disabled fails `a_stale_command_line_never_seen_is_kept_before_the_latest`.

### New finding

[minor] crates/vr-ide/tests/ssh_e2e.rs:502-515 — the scan count is loaded after the cmdline is read, so a preempted machine thread can over-label and give a false red
Scenario: the machine thread reads the shell's stat and cmdline while the helper is still alive, then gets descheduled before `scans.load`. Meanwhile the helper exits normally (the tabs closed first) and tree scans H+1 and H+2 start. The shell is then labelled H+2, `outlived` flags it, and the AC-9 problem fires with no product defect. Two things must coincide: the machine thread stalls for more than one tree scan (~3 ms, possible under concurrent heavy builds), and the stall falls in a window of a few microseconds at the exact moment the helper exits. That is very unlikely, but it is not zero.
Fix: read `scans` before `stat(p.pid)` in `procs_in` and use that value as the label. Scan `n` then started before the liveness read, and `n >= H+2` proves the shell was alive after the helper was gone, however long the thread stalls. The `+1` slack and both unit tests stay as they are.

## Rule check S2-25 (quick pass 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-9 | pass | shell-order window narrowed to about one tree scan (:515, :601, :1495); tab and process order unchanged |
| SEC-S2-28 | pass | a pre-exec cmdline that was never recorded is now kept and canary-checked (:562-565, :695) |
| SEC-S2-12 | pass | env bookkeeping unchanged: a stale insert leaves `env` and `kind` alone |
| REAL | pass | no product code; the unit tests drive only the test's own bookkeeping |
| BASE-3 | pass | the notes report ssh_e2e 10/10 twice, clippy exit 0 and fmt check exit 0 |
| BASE-51 | pass | two mutant reds (q1-red.log), restored by cp+cmp; the shared dist was not touched |
| USER-21 | pass | round diff: neutral names only (pid 4242, cmdlines "A" and "B") |
| COST-26 | pass | only ssh_e2e.rs changed |

APPROVED
