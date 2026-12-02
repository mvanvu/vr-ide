# Review R30: end-to-end tests of the remote workspace (code + security, tests as evidence)

Tools used: Read, Bash (read-only git/grep/ps, plus the one allowed run), Skill. Write was used only for this file.
Diff: `git -C .claude/worktrees/r30 show HEAD` (8a9a54d). Run: `VR_REMOTE_E2E_REQUIRE=1 cargo test -p vr-remote --test e2e_install` → 9 passed, 2.9 s, exit 0. Afterwards no `r30-`/`r30s-` process was left. One helper seen at 11:02:05 belonged to another session's e2e_drop run; it was gone at the next check.

## Files read
- crates/vr-remote/tests/common/mod.rs: read
- crates/vr-remote/tests/e2e_install.rs: read
- crates/vr-remote/tests/e2e_drop.rs: read
- crates/vr-remote/tests/e2e_sshd.rs: read
- Followed: src/session.rs (Guard/end → killer kills the ssh group), src/remote.rs (watch holds a Weak), src/ssh/process.rs (Killer), src/ssh/argv.rs (ControlPersist=no), vr-term Terminal::drop, tests/install.rs and tests/reconnect.rs (forbidden_word argv snapshots), threat model SEC-R2/4/5/15/16/20/25/26, board rows R30 and FR-15.

## Findings

[major] crates/vr-remote/tests/common/mod.rs:84-88, e2e_sshd.rs:254-259, e2e_install.rs:83-94: a missing build passes green, and the SKIP line meant to show it is hidden
Scenario: on a machine without `dist/server`, the row's own command `cargo test -p vr-remote e2e_` (board row R30, which has no `VR_REMOTE_E2E_REQUIRE=1`) reports all 16 cases `ok`. libtest captures `eprintln!` for passing tests, so the "visible" SKIP line is never printed without `--nocapture`. The sshd case returns before `need!` when `/usr/sbin/sshd` is missing, so `REQUIRE=1` does not cover it at all. The AC-R21 hash comparison drops to a captured `NOTE` when the manifest comes from somewhere else. In each case the evidence for every AC and SEC row above disappears, and nobody sees it.
Fix: when `REQUIRE=1`, the sshd check and the manifest-origin check must panic the same way the build check does. Put `VR_REMOTE_E2E_REQUIRE=1` in the row's test command and in the sign-off/QC commands. A better option is to invert the default (see the opinion below).

[major] crates/vr-remote/tests/e2e_drop.rs:346-356 (and common/mod.rs Host: no Drop guard): a panic leaves a SIGSTOPped helper running forever
Scenario: in `cut_before_end`, the helper gets SIGSTOP. If the wait on line 351 times out under load, the test panics before the SIGCONT on line 356. Dropping `Remote` SIGKILLs the ssh process group, but the relayed helper runs in its own session (`setsid` in SHIM), so the kill does not reach it. The kernel's orphaned-process-group SIGHUP/SIGCONT does not apply either, because the helper's group is in a different session from its parent. The stopped helper then stays on the runner indefinitely. More generally, no test kills what it recorded: if the property under test breaks (for example the drop ladder fails to kill `sleep 991/992/1000`), those processes outlive the failed test. The `TempDir` is removed under them.
Fix: add a `Drop` on `Host` (or a guard in `Win`) that sends CONT and then KILL to `helper.pid` (if present), sends KILL to the ssh process group, and SIGKILLs each pid from `procs_under(root)`. The pids all belong to the test, so BASE-15 is respected.

[minor] crates/vr-remote/tests/common/mod.rs:543, e2e_drop.rs:507: the SEC-R26 client-log check has no positive control
Scenario: `let _ = set_global_default(...)` ignores a failure. If another subscriber installs first, or someone enables a `tracing` `max_level_*` feature, `client_text` is empty and all six "client log holds" asserts pass without checking anything. M4 proved the capture works today, but nothing keeps it working. The canaries also leave out two items from the SEC-R26 list: pre-sentinel text and server paths beyond the root index.
Fix: assert that `set_global_default` returned Ok on first init, and that `client_text` contains a known event (for example "remote session ended" from the shutdown). Put a canary in the workspace folder name and one in a `noise()` banner, and grep for both.

[minor] crates/vr-remote/tests/e2e_drop.rs:345-357: AC-R14 "cut before End" never proves the write had started
Scenario: the helper is stopped before the save's first byte. If a regression made it drop the request before opening the temp file, "old file intact" would still pass. The F1 test shows a temp file appears in about 2 of 3 runs, but the green test does not assert it.
Fix: assert that the cut happened mid-write. For example, delay the stop: let the helper run, wait for `.a.txt.vr-tmp.*` to appear, then SIGSTOP the upstream relay (`ssh_pid`) and kill. Alternatively assert that a temp existed before the helper exited.

[minor] crates/vr-remote/tests/e2e_drop.rs:239: SEC-R4 can fail falsely on a shared machine
Scenario: `/proc/net/unix` has no owner uid, and some processes are non-dumpable on purpose (ssh-agent, gpg-agent, any root daemon). If one of them opens a listening unix socket during the window, it stays "unattributed" through all three reads and the test goes red. This is a flake risk, not a vacuous pass. M6 shows the check does catch real cases.
Fix: count a unix socket as a suspect only when its path is under `h.root`, or when it is abstract and was not in `before` and its owning process is the helper's. Alternatively, as a second witness, compare the socket count before and after the helper starts while no other test runs (`--test-threads=1` for this case).

[minor] crates/vr-remote/tests/e2e_sshd.rs:85-99: sshd hermeticity
Scenario: sshd `chdir`s to the passwd home and runs the user's real `~/.ssh/rc` if one exists. That is a read of the real home's `.ssh` and runs the user's code. The free-port probe is a TOCTOU, but harmless: `StrictHostKeyChecking yes` together with the temp `known_hosts` blocks a foreign listener.
Fix: add `PermitUserRC no` to sshd_config. Optionally retry `Sshd::start` once if sshd.log shows a bind error.

[minor] crates/vr-remote/tests/e2e_install.rs:267: the BadDir check is weak
Scenario: `dir.starts_with(&setting[..3])` accepts any message naming `~/.` or `~/a`. A regression that names the wrong folder (for example the install dir when the version dir is the link) still passes.
Fix: give each case its expected folder (`~/.vr-ide-server`, `~/.vr-ide-server/<ver>`, `~`, `~/a`) and compare for equality.

## Answers to the brief
- **Vacuity**: every process check first proves it can see the process (`wait_running` on the sleeps, helper found by cmdline, `cmdline == installed --stdio`), and only then asserts it is gone. The helper's hidden `/proc` is handled through cmdline and the namespace-wide net tables. Waits fail when they time out (`wait_for` returns false and is wrapped in an assert, `until` panics). The only vacuous paths are the hidden skips (finding 1) and the client capture (finding 3).
- **Determinism**: no fixed sleeps. Polls run every 10 ms with bounds T=20 s, AFTER_DROP=25 s and SILENCE+25 s. Note: with `ping_every` at 3600 s, the helper's 30 s silence rule would also end any relayed case that runs longer than 30 s. None does today.
- **Isolation**: a temp root in mode 0700, fake HOME and helper paths under it. The sshd binds `ListenAddress 127.0.0.1` with a temp host key, `authorized_keys`, `known_hosts` and `-F` config. Because of `-F`, the ssh client neither reads nor creates `~/.ssh`. `SetEnv HOME` is checked before anything is installed. The local process HOME stays real, but nothing in the flow writes there (exe_dir and cache_dir point to `nowhere`).
- **Shim/FIFO relay**: it matches sshd's behavior. The helper gets its own session, as with sshd's `setsid`. Killing the ssh process group closes the FIFO writer (stdin EOF), the reader of the output FIFO disappears (EPIPE), and stderr goes to a file. The `setsid` utility execs without forking (the background child is not a group leader), so `$!` is the helper. `alive(helper)` at e2e_drop.rs:192 would catch it otherwise.
- **R30-F1 / FR-15**: documented well enough. The ignore reason, the mechanism, the reproduction command and the code locations (in the notes) match FR-15 (`conn.rs`, `fs_write.rs`, "×10"). One loop of 3 iterations at about 2/3 failure each would still hide an unfixed build about 4% of the time. FR-15's 10 runs bring that down to about 30 iterations, which is enough. Suggestion: name `conn.rs wait_grace` / `fs_write.rs receive` in the test's doc comment too.
- **`VR_REMOTE_E2E_REQUIRE=1` at sign-off: yes.** Sign-off evidence must not depend on a line libtest hides. Better still, invert it: require by default, and let `VR_REMOTE_E2E_SKIP=1` opt out for contributors without the musl build, with that variable named in the panic message.

## Rule check R30
| Rule | Status | Evidence |
|---|---|---|
| AC-R3 | pass | e2e_install fresh: modes 0700/0700/0500, sha = dist, Uploading step, reuse keeps the same inode and uploads nothing; e2e_sshd (real sshd) |
| AC-R4 | pass | 7 unsafe setups → BadDir + nothing_ran + link target untouched; NoHasher. The temp file left after a cut is R30-F1 → FR-15 (ignored test). Weak folder check: minor |
| AC-R13 | pass | `until(Stalled)` panics on timeout (e2e_drop:188); e2e_sshd checks the state leaves Connected |
| AC-R14 | pass | rename then cut: inode unchanged, lost_saves 1→0 (M5). Cut before End: old bytes and inode kept; the write starting is not proven (minor) |
| AC-R15 | pass | escaped setsid/double-fork children and shell jobs are seen first, then gone; heartbeat case with the ssh group stopped |
| AC-R16 | pass | shutdown → helper pid dead + `procs_under(root)` empty; sshd: socket removed, no ssh left |
| AC-R21 | pass | both triples, compiled = dist sha/size, `--check-binary`. The origin fallback is silent (finding 1) |
| AC-R22 | pass | StartGarbage < 10 s with no process left; logs without content |
| SEC-R2 | pass | tampered via rename and via link → re-upload, `ran` marker absent (M2); NoHasher; 3 parallel connects → one binary, no temp |
| SEC-R4 | pass | namespace net tables minus readable fd owners (M6 red); flake risk (minor) |
| SEC-R5 | pass | MOTD + wrong-nonce marker + real-looking frame → connects (accepting it would make the frame a protocol violation); over the cap → one error |
| SEC-R15 | pass | inode unchanged after replay, file holds new bytes once, no temp |
| SEC-R16 | pass | Failed(DifferentServer); second log has hello and zero ` req ` with positive control on log1 (M1); save writes nothing in either home |
| SEC-R20 | pass | /proc cwd/cmdline scan finds processes outside the group and session; grace seam 300 ms |
| SEC-R25 | pass | login argv through forbidden_word plus real sshd using only user config; the argv of every call is covered by tests/install.rs:419 and tests/reconnect.rs:1282 |
| SEC-R26 | pass | six canaries absent from the helper log (0600, `req` positive control) and the client trace (M4); exe link denied. No positive control on the client capture; path and pre-sentinel canaries missing (minor) |
| BASE-3 | fail | evidence can pass silently without the build or sshd (finding 1, major) |
| BASE-9 | pass | sshd on 127.0.0.1, temp keys, HOME checked before install; `PermitUserRC no` missing (minor) |
| BASE-15 | pass | only pids and groups the test recorded are signalled |
| COST-3 | pass | no fixed sleeps; every wait is bounded |
| COST-9 | fail | a SIGSTOPped helper is left on a panic path; no Drop guard (finding 2, major) |

CHANGES_REQUESTED

## Fix round 1 re-check
Scope: `git -C .claude/worktrees/r30 diff HEAD` (the 4 test files, uncommitted, on top of 8a9a54d) and "## Fix round 1" in 04_dev_R30.md. No test run in this round (the developer ran e2e 4 times and the whole crate once). The ps check after this round found no `/tmp/r30*` process and no fake sleeps.

### Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| major: hidden skip / missing build | fixed | `cannot_run` panics by default; only `VR_REMOTE_E2E_SKIP=1` (exactly "1") skips. It covers the build (`built`), sshd (now checked before `need!`) and the non-dist manifest (AC-R21). The board's command now fails without the build. |
| major: no cleanup on panic | fixed | `Drop for Host` → `reap` (CONT+KILL of the helper, KILL of the ssh group, sweep of the root, 5 s bound, never panics). `Drop for Host` runs before `_tmp` is removed. New test `e2e_drop_a_panicking_case_leaves_no_process` (stopped helper + escaped sleeps; pid and cmdline pairs checked; it kills leftovers before asserting). It was red with the guard disabled (MB). |
| SEC-R26 positive control + canaries | fixed | `installed` asserted; "remote session ended", "start marker seen", "remote session connected" and `op=` required; path and banner canaries added (MP and MN red). |
| AC-R14 write started | fixed | Upstream relay STOP → helper CONT → `.vr-tmp.` must appear → kill. The pipe plus cat's buffer hold far less than 6 MiB, so `End` can never arrive (ME red). |
| SEC-R4 false red | fixed, with no new false pass | A helper socket closes when the helper exits, so it stays a suspect and fails the test (MD red). A socket that outlives the helper needs another holder: the helper's children have readable fds, so their sockets were already "owned" (unchanged from round 0), and those children are dead after `assert_all_gone`. Only a non-dumpable outsider holding the fd would be filtered. Inode reuse within one test is negligible. Note: the old M6 shape (a listener that outlives the helper) is now filtered on purpose; MD replaces it as the red proof. |
| sshd `PermitUserRC no` | fixed | sshd_config |
| BadDir exact | fixed | `assert_eq!(dir, setting)` (the `BadDir.dir` field is the displayed `InstallDir`) |
| F1 doc | fixed | names conn.rs `wait_grace` / fs_write.rs `receive` and FR-15 |

### New findings
[minor] crates/vr-remote/tests/common/mod.rs:526-540 (`reap` via `procs_under`): the sweep can KILL a process that only names the test path
Scenario: `procs_under` matches `cmd.contains(root)`. While a case runs, a developer debugging it runs `tail -f /tmp/r30-XXXX/home/.vr-ide-server/<ver>/log` (or `ls`/`less` on that path). `Host::drop` → `reap` sends that process SIGKILL. Pid reuse itself is safe: a recorded pid is signalled only while its cwd is under the unique temp root or its cmdline names that root, and the check and the kill are microseconds apart. The `contains` match is the gap: a process outside the test can satisfy it. Before this round, `procs_under` only fed assertions; now it decides who gets killed.
Fix: in `procs_under`, match on cmdline with `cmd.starts_with(&*root)` instead of `contains`. The helper's argv[0] is the installed path under the root, and the ssh wrapper `/usr/bin/ssh -F <dir>/…` is the ssh child of the `Sshd` case, already found by cwd in `state`. If the wrapper does need matching, match `argv[0]` or that exact prefix.

[minor] crates/vr-remote/tests/e2e_sshd.rs:52-60 (`Drop for Sshd`): the login pids are signalled without a fresh identity check
Scenario: `descendants()` is taken, then `child.kill()` + `child.wait()` run, and only then are those pids sent SIGKILL. A login process that exits in that window (for example a session ending as the server dies) can have its pid handed to another program of the user before the KILL arrives. The window is milliseconds and the pid would have to wrap, so this is unlikely, but it is the pid-reuse case the brief asked to rule out.
Fix: open a pidfd for each descendant when it is collected (`rustix::process::pidfd_open`) and signal through it (`pidfd_send_signal`). A cheaper alternative: before each KILL, re-check that the pid's cmdline equals the one collected and that it still descends from the per-login sshd (the same pid-and-cmdline pair check the panic test uses).

### Rule check R30 (round 1 changes)
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | missing build, sshd or dist manifest → failure by default (MA, MA2, MA3) |
| COST-9 | pass | Host and Sshd drop guards; panic test (MB) |
| BASE-15 | pass | only pids found under the test root, or that test's sshd descendants, are signalled; the two narrow gaps above are minor |
| BASE-9 | pass | `PermitUserRC no`; isolation otherwise unchanged |
| AC-R14 | pass | the temp file must appear before the cut (ME) |
| SEC-R4 | pass | the post-exit filter keeps the helper's sockets as suspects (MD red); no new false pass |
| SEC-R26 | pass | positive control (MC) + path and banner canaries (MP, MN) |
| AC-R4 | pass | exact BadDir folder |

Both majors are fixed. The two new minors should be fixed before merge (one line, and a pidfd or re-check), but they do not block.

APPROVED

## Quick pass re-check
Scope: `git -C .claude/worktrees/r30 diff HEAD` (common/mod.rs `scan_under`/`Proc`/`signal_same`/`reap`/`descendants`, e2e_sshd.rs `Drop for Sshd`, e2e_drop.rs new test) and "## Quick pass" in 04_dev_R30.md. No run in this pass (the developer ran e2e twice: 8 passed + 1 ignored / 9 / 1; guard clean).

| Round 1 minor | Status | Evidence |
|---|---|---|
| `reap` kills a process that only names the root in its arguments | fixed | `scan_under` matches cwd under root (component-wise `starts_with`) or argv[0] starting with `<root>/`. A `tail`/`ls`/`less` naming the path no longer matches. The trailing `/` also stops a sibling temp dir sharing the prefix from matching. The helper (argv[0] = installed path) and the shim and agent processes (cwd under root) are still found; the panic test still sees ≥5 and ends them. Test `e2e_drop_reap_spares_bystanders_and_reused_pids`: `tail -f <root>/bin/home` started from `/` survives, `sleep 1000` in root is ended (QA red). |
| `Drop for Sshd` kills pre-collected pids without a check | fixed | `descendants` returns `Proc {pid, start}`; every kill in `reap` and `Drop for Sshd` goes through `signal_same`: `pidfd_open` → start time re-read → `pidfd_send_signal`. This is sound for both orderings. If the pid was reused before the open, the pidfd pins the newcomer, the start time differs and nothing is sent. If the process dies after the check, the signal goes to the pinned dead process (ESRCH), never to a newcomer that took the number. The only theoretical hole is a full pid wrap within one clock tick (10 ms), which is negligible. The stale identity (start+1) is not sent and the current one is (QB red). |

Other checks:
- `scan_under` reads the identity before and after the folder check, so a pid that changes hands during the check is dropped.
- The ssh group is now ended member by member, through the same identity-checked path.
- `reap` still never panics and is bounded at 5 s.
- The new test cleans up its own children before asserting.
- BASE-15: pass. No process outside the test is signalled, including after pid reuse.

No new findings.

APPROVED
