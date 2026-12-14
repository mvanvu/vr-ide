# Review S2-6 (code + security), diff abf37611 (base e756ea2f)

Tools available: Read, Bash (read-only git/grep), Write (this file only), Skill.

## Findings

[major] crates/vr-remote/src/ssh/master.rs:308-312 — CWE-345: text the server sends counts as ssh's own host-key marker (SEC-S2-18, SEC-S2-20)
Data path: SSH_MSG_DISCONNECT text → `ssh: Received disconnect from <ip> port 22:2: <text>`. The client logs this line at ERROR level, so `LogLevel=ERROR` keeps it on stderr; it is the same path as the test's own "Too many authentication failures" sample at tests/master.rs:626. That line goes into `classify_exit` → `has("REMOTE HOST IDENTIFICATION HAS CHANGED")`, which matches the marker anywhere in any line.
Exploit: a network attacker (a plaintext DISCONNECT before or during key exchange) or a fake server sends a reason holding that marker. The result is `MasterExit::HostKeyChanged` → `Login(HostKeyChanged)` → AC-5's blocking "host key changed" row with the `ssh-keygen -R` hint (and S2-15's Copy Command). A user who follows the hint deletes the real known_hosts entry. The next connect then shows S4 for the attacker's key. The `Host key verification failed.` exact-line test can also be forged, because ssh's stderr vis encoding lets a newline through.
Fix: read the host-key markers only from lines before the first line that starts with `Received disconnect from` or `Disconnected from`, and require the marker at the start of ssh's own `@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!` line. AuthFailed may keep reading the disconnect reason, because a wrong match only stops automation. Add classify rows: a disconnect line carrying each marker → `Other(Some(255))`.

[minor] master.rs:228-237 — the target-word check is a block list
Scenario: the words before the host only go through `forbidden_word(rest, false)`. `-S <path>` (it overrides the earlier `-o ControlPath`, which breaks SEC-S2-14), `-F`, `-E <file>` (stderr goes to a file, so nothing can be classified), `-J`, `-M`, `-oKnownHostsCommand=…` and combined `-fN` all pass. Today no saved-connection target builder exists yet (S2-10), so this is defence in depth only.
Fix: an allow list in `master_argv`: only `-p <1..65535>` and `-l <value not starting with '-'>` pairs before the host.

[minor] tests/master.rs:562, 570-583; tests/reconnect.rs:1582 — the test result depends on 2 s budgets under load
Scenario: `MasterEnd::Exited` and ops `"exit\n"` need the fake's `-O exit` client to finish inside `send_exit(END_STEP)` and the trap to run inside the next 2 s. The hang test also needs the `term` trap to write within 2 s before SIGKILL. On a busy machine (several run-heavy slots) the first two tests get `Terminated` and go red. The load run used only 2 processes.
Fix: assert the order (ops start with `exit`; the result is not `Killed`). In the hang test, assert `Killed`, that `exit` comes before `term` (checked with `contains`), and that the group is empty.

[minor] supervisor.rs:266-268, 145 — the slot lock is held while the old master stops, and the slot has no end-order contract
Scenario: in `if let Some(old) = lock(slot).take() { old.stop(..) }` the guard lives through the block (edition 2024), so the lock is held for up to about 8 s with a hung master, and a Disconnect on the UI thread that locks the slot waits that long. If vr-ide ends the slot while `restart_master` runs, the master stored after `wait_up` is Ok is left in the slot. `spawn_master`'s `-V`/`-G`/`-O check` calls ignore `stop` (up to 3×10 s).
Fix: `let old = lock(slot).take(); if let Some(old) = old {…}`. In the `MasterSlot` doc, say "end it only after `Supervisor::stop` returned; never hold the slot while stopping". Pass `stop.flag()` to those runs.

[minor] supervisor.rs:204 — `with_master` with a fixed spec (deviation 5). Does S2-11 need a fresh token? Yes.
Scenario: SEC-S2-15 makes a token valid only while its attempt runs, and it registers the new master's pid for the ppid check. A static `MasterSpec` can do neither. A Password or Key connector built this way would have every askpass request refused → `Login(AuthFailed)` on each auto-reconnect, so AC-10 breaks for password hosts. No production caller exists yet.
Fix: write in the doc that it is for agent logins and tests only, and hand S2-11 the rule: its IDE connector mints a token per restart, registers `master.pid()` and invalidates the token after `wait_up`. A per-restart callback (`FnMut() -> MasterSpec` plus a pid hook) would also work.

[minor] master.rs:139-175 — BASE-16: `master_config` repeats `control::user_config`/`parse_config` (the `ssh -G` run, the error mapping, the key/value loop), and each connect spawns `ssh -G` twice.
Fix: one `ssh_g(ep)` read that both use.

[minor, uncertain] master.rs:538-553 — `stop` returns `Exited` once the leader is reaped and never signals the group, and after the reap `signal()` can no longer reach it.
Scenario: a ProxyCommand that ignores ssh's SIGHUP outlives Disconnect (SEC-S2-21 "no child left").
Fix: for session masters, send SIGKILL to the group in `reap` between the `NOWAIT` waitid and `child.wait()`, while the zombie leader still holds the pgid.

Deviations: 1–4 are acceptable. 1 is required by D-SSH2-8 amended. 2 is safer than an unread pipe. 3 works because `restart_master` checks `stop.is_set()` before mapping the result, and S2-10 must do the same. Deviation 5: see above. BACKOFF 1/4/16 s gives 3 tries as AC-10 asks. Unknown ends (exit 0, signals, other text) all stay `Other` → passing within 3 tries, and only a `-O check` that names this pid counts as up. The new-session mutation that was not run would be caught: without `setsid` the master inherits the child's controlling tty, so tty.log reads `tty-open` and the canary reaches the pty. `pgrp_session == (pid, pid)` in master.rs:546 would also fail.

## Files read
crates/vr-remote/src/ssh/{master.rs, argv.rs, control.rs, process.rs, mod.rs}, src/supervisor.rs, src/remote.rs, src/error.rs (Ssh Debug), Cargo.toml, tests/master.rs, tests/reconnect.rs (diff), tests/bin/fake-ssh, tests/common/mod.rs (T), crates/vr-ide/src/remote/lifecycle.rs (diff); workspace: 02_threat-model-ssh2.md, 01_spec-ssh2.md AC-5/9/10, 02_plan-ssh2.md S2-6, 02_tasks-ssh2.md rows S2-6/9/10/11, 04_dev_S2-6.md, 04_dev_S2-1.md decisions, decisions.md D-SSH2-*.

## Rule check S2-6
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-12 | pass | `ASKPASS_ENV` removed in every `SshEndpoint::command` (argv.rs:103); set only in `spawn_master` with a name allow list; tested in master.rs (hidden calls, master-env.log, canary) |
| SEC-S2-13 | pass | argv per auth kind × version × host-key word; setsid + PDEATHSIG + getppid check (process.rs:125-133); stdin null; floor 8.4; FORBIDDEN 17; fork-away → `-O exit` + error |
| SEC-S2-14 | pass | `plan_owned`; a `-G` controlpath is ignored (test); `end` → `-O exit` + folder removed; `sweep_stale` with lstat/owner/pid checks (target `-S` gap: minor 1) |
| SEC-S2-18 | fail | markers read from server-controlled disconnect text (major 1) |
| SEC-S2-19 | pass | 3 tries; Login stops at once, then Retry only; tests for each LoginStop and for a refused password after 1 prompt |
| SEC-S2-20 | fail | tail never logged or in Debug (pass), but ssh output is trusted for the host-key class (major 1) |
| SEC-S2-21 | pass | `-O exit` → 2 s → TERM → 2 s → KILL → folder removed; tested (hang mode); group remnant: minor, uncertain |
| SEC-S2-22 | pass | PDEATHSIG from one long-lived thread; kill -9 and panic tests; reload part is n-o (not this task) |
| AC-5 | fail | the class can be forged (major 1); real changed key → `Login(HostKeyChanged)` with no prompt |
| AC-9 | pass | master end order (the vr-remote part) |
| AC-10 | pass | BACKOFF 3 tries, `Reconnecting{n}`; password restart depends on S2-11 (minor 5) |
| BASE-16 | pass | reuse table holds; `ssh -G` duplication is minor 6 |
| BASE-51 | pass | 9 mutations red; the setsid mutation that was not run is caught by the tty test and by master.rs:546 |
| D-NOAI-15 | pass | grep of added lines: no history wording |
| USER-21 | pass | only host.example / testhost / /home/user in the diff |
| USER-22 | n-a | nothing removed |

CHANGES_REQUESTED

## Re-check 1 (33ca127b)
Read only this round's diff (base abf37611), the fix-round notes and the S2-1 raw capture (`qa-artifacts/S2-1/capture.log`).

| Finding | Status | Evidence |
|---|---|---|
| major: server text read as the host-key marker | closed | `classify_exit` reads host-key classes only from lines before the first `SERVER_TEXT` line, none from a tail cut at its start; `HostKeyChanged` = warning line at line start, then ssh's exact refusal line. New rows (each server intro × marker, on its own line and joined) and fake `disconnect` e2e → `Other(Some(255))`; mutations of the cut and the SERVER_TEXT stop made them red |
| minor 1: block list before the host | closed | `port_user_pairs` allow list (`-p 1..65535`, `-l` not empty and not starting with `-`); `-S/-F/-E/-J/-M/-oKnownHostsCommand/-fN/-v`, bad ports, dangling pairs refused |
| minor 2: 2 s timing oracles | closed | tests assert step order and `!= Killed`, not a step finishing inside its 2 s budget |
| minor 3: slot lock held, no end order | closed | `let old = lock(slot).take();` then stop; end order written on `MasterSlot`; stop flag reaches `-V`/`-G`/`-O check` |
| minor 4: fixed askpass spec | moved | S2-11 board row now holds the per-restart token + pid registration and the replacement of `with_master`'s fixed spec |
| minor 5: duplicate `ssh -G` | closed | `control::read_config` is the one run; `MasterConfig.user` carries controlpath/forwardagent; test counts one `-G` per start. A saved connect needs no second run only if S2-10 uses `master.config().user` instead of `install`'s `user_config` (note for S2-10) |
| minor 6: group left after the leader exits | closed | SIGKILL to the group in `reap` for session masters; `proxy-stays` test |

Changes outside the brief:
- (a) `cancel` on `spawn_master`/`ssh_version`/`master_config` with `MasterError::Cancelled` → `Connect(Cancelled)` → `Next::Stop`: correct. A set flag spawns nothing (checked before `-V` and after `-O check`). A cancel arriving after that last check is caught by `wait_up` (`Other(None)`) → `stop()` → `Cancelled`. The test is not timed (it waits on the log, then expects `Cancelled`). Note, not a finding: a `-V` timeout still maps to `NoSsh` ("install the OpenSSH client"), as before this round.
- (b) Stricter host-key reading still meets AC-5 for real ssh output. In the S2-1 capture (OpenSSH 9.6, CRLF lines), every `StrictHostKeyChecking` value the master can carry (yes / accept-new / ask = the default) prints the `@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @` line, then `Host key verification failed.`, with no server-text line before them → `HostKeyChanged`. The only shape without the refusal line is `StrictHostKeyChecking=no`, which the master never emits (it maps to `ask`). A cut tail or a missing refusal line → `Other(255)`, which is the safe side. ssh still refuses the key before any auth, so no secret is granted and nothing is accepted. Automation retries at most 3 times, then `GaveUp`, and Details still show ssh's text. Ordering is safe: a real server-text line (disconnect, method list, offer) always ends the connection, so it never comes before ssh's own host-key check.
- Group SIGKILL in `reap` cannot hit an unrelated group. It runs only after the NOWAIT `waitid` reports that the leader exited and before `child.wait()` reaps it. The zombie keeps the pid reserved, so no new process can take that number. The group was created by the leader's own `setsid` (pgid = sid = pid), and a session leader cannot leave its group, so every member is in that session. A daemonised fork gets a new session and is left alone (it is ended by `-O exit`). If the process auto-reaps (`ECHILD`), `exited` is false and no signal is sent.

No new findings.

## Rule check S2-6
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-12 | pass | unchanged this round; askpass variables only on the master |
| SEC-S2-13 | pass | allow list before the host; cancel spawns nothing; floor, setsid, PDEATHSIG unchanged |
| SEC-S2-14 | pass | `-S` can no longer move the socket (allow list); `plan_owned`, `sweep_stale` unchanged |
| SEC-S2-18 | pass | host-key classes only from ssh's own lines; real 9.6 capture still reads `HostKeyChanged` |
| SEC-S2-19 | pass | 3 tries, Login stops at once; `Cancelled` → Stop |
| SEC-S2-20 | pass | ssh output not trusted for host-key classes; tail never logged (test still passes) |
| SEC-S2-21 | pass | end order unchanged; group remnants SIGKILLed before the reap |
| SEC-S2-22 | pass | PDEATHSIG and panic tests unchanged; reload part n-o (other task) |
| AC-5 | pass | real changed-key output → `HostKeyChanged` → `Login(HostKeyChanged)`; forged → `Other` |
| AC-9 | pass | master end order (vr-remote part) |
| AC-10 | pass | BACKOFF 3 tries; password restart belongs to S2-11 (row updated) |
| BASE-16 | pass | one `ssh -G` reader shared by `user_config` and `master_config` |
| BASE-51 | pass | tests red first (6 failures each for its finding), then mutation batches A/B red and restored (`cmp` identical) |
| D-NOAI-15 | pass | grep of the round's added lines: no history wording |
| USER-21 | pass | only example hosts and paths in the diff |
| USER-22 | n-a | nothing removed |

APPROVED
