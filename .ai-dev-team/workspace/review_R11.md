# Review R11 — Server PTY + process cleanup + drop timer (code + security)

Tools available: Read, Bash (read-only use), Write (this report only), Skill, SendMessage, SubagentHandback.
Scope: `git -C .claude/worktrees/r11 show HEAD` (560476b on r11-task). Suites not run (brief item 8).

## Files read
- `crates/vr-server/src/procs.rs` — read (whole diff)
- `crates/vr-server/src/pty.rs` — read (whole file)
- `crates/vr-server/tests/pty.rs` — read (test list, helpers, fd/zombie filter)
- `crates/vr-server/tests/drop.rs` — read (test list, helpers)
- Followed contracts: `conn.rs` 660-712 (drop/shutdown → procs hooks), `main.rs` 1-80 (harden, subreaper, SIGHUP handler), `hello.rs` shell fallback, master `vr-git/src/cmd.rs` 397-414 (git `setsid`, merge interaction)

## Findings

[major] crates/vr-server/src/procs.rs:420-433 — orphans that stay in a PTY session are never reaped (zombie leak)
Scenario: `reap` reaps only pids in `known`, and `record` never puts a session member into `known` (line 330). The helper is a child subreaper (`main.rs:39`). In a remote terminal, `(sleep 1 &)` or any script that backgrounds a job and exits orphans `sleep` inside the PTY session. The orphan is re-parented to the helper, exits, and stays `<defunct>` under vr-server for the rest of the connection. Zombies count against `RLIMIT_NPROC`. `wait_gone` ignores zombies, and the tests filter them out too (`tests/pty.rs:305`), so nothing catches this.
Fix: in `reap`, also reap `p.state == b'Z' && p.ppid == my_pid && st.sessions.contains_key(&p.session) && !st.sessions.contains_key(&p.pid)` (the leader stays with its own waiter). Add a test: shell runs `(sleep 0.2 &); sleep 3`, then assert no `Z` child of the helper pid.

[major] crates/vr-server/src/procs.rs:112-135, 384-400 — CWE-283: cleanup can kill an unrelated session that reused an old session id. Security: medium.
Data path: `sessions` keeps every exited leader (`exited=true`) until `cleanup`. Entries are pruned only in `track`, and only once 32 entries exist → `members()` matches `sids.contains(&p.session)` with no ownership check → `send()`. Its start-time check only confirms the process it is about to signal.
Exploit/scenario: a tab's whole session ends, so its pid P is free again. After the pid counter wraps (minutes to hours on hosts with `pid_max=32768`, containers, busy build servers), another process of the same user gets pid P and calls `setsid`. Examples: a second vr-ide window's helper starting its shell (a different process, so `LEADERS` does not protect it), a `tmux` server, an sshd session. When this connection drops or shuts down, the ladder sends HUP/TERM/KILL to that whole foreign session.
Fix: drop an exited session as soon as a scan finds no process whose session is that id. The kernel does not reuse P while a member lives. Do this in `record` (that covers `tick`, `pass` and `wait_gone`), and drive `tick` from something that still runs when no PTY loop does (for example `live()`, or a connection timer). Today `tick` runs only inside PTY loops, so after the last tab closes nothing would prune until cleanup.

[major] crates/vr-server/src/pty.rs:366-376 — PTY children inherit the helper's hardening umask 077
Scenario: `harden()` sets `umask(0o077)` (`main.rs:30`). The umask survives fork and exec, and `-bash` with no PAM login does not reset it. Files that the user or an agent creates in a remote terminal come out 0600 and directories 0700. A plain `ssh host` gives 022. Group-shared checkouts and files a web server must read break. A related problem: `RLIMIT_CORE` with `maximum: 0` means `ulimit -c` can never be raised in a remote terminal.
Fix: save the umask before `harden()` (main.rs passes it in `ServeOptions` or a `OnceLock`) and call `rustix::process::umask(saved)` in the `pre_exec` closure (async-signal-safe). For core files, set only `current: 0` in `harden` (that is R5's file; rider). Add a test: child prints `umask` → 0022 (the value the helper saw at start).

[minor] crates/vr-server/src/pty.rs:498, 518-522 — if the waiter thread fails to start, the leader is left a zombie
Scenario: `Builder::spawn` fails, which drops the closure and the `Child` with it. `kill_now` kills the session but nothing waits on the leader.
Fix: on that path, after `kill_now`, call `waitpid(Some(pid), WaitOptions::empty())`.

Judged as acceptable:
- Deviations: the 1 s + 4 s ladder (SIGKILL at 5 s, which fits the SEC-R20 wording and the client's 10 s Shutdown deadline). `root=None` → passwd home. `root_dir` answers NotFound until R10b (the R10b board row carries the rider). Unrecorded `setsid` orphans are swept at cleanup, not on tab close. Cancel runs the ladder instead of an immediate SIGKILL: closing the tab starts the end at once, and `PtySignal::Kill` exists.
- Child fd hygiene: explicit slave stdio is dup2'd over fds 0/1/2 before `pre_exec`. The order is `setsid` → `TIOCSCTTY(0)` → `fchdir` → CLOEXEC sweep over fds 3 up to min(nofile, 65536). The SIGHUP handler (not SIG_IGN) resets at exec. The agent PATH filter, the env filter (helper env minus `TERM`/`VR_SERVER_*`/`VR_IDE_*`, client env limited to `COLORTERM`/`LANG`/`LC_*`), the credit and 1 MiB caps, pidfd plus start time, never the helper's own session, the `closed` flag against a racing spawn, and the drop path (stop reading → grace → cleanup) all hold.
- Merge interaction: on master, vr-git runs git with `setsid` as a direct child of the helper. The adopted sweep at cleanup also signals those sessions, after their streams were already cancelled; that is harmless. `reap` leaves them to vr-git's own `wait`, which is correct.

## Rule check R11
| Rule | Result | Evidence |
|---|---|---|
| AC-R9 | pass (server part) | login shell `-<name>`, cwd beneath home, resize, Cancel → ladder; cwd inside a workspace root deferred to R10b (board row 25) |
| AC-R10 | pass | `find_tool` uses absolute entries only, so a missing tool → `NoTool`; no client credential variable passes `client_var_allowed` |
| AC-R15 | pass | `stop_reading` → reader stop (pty.rs:649-685), conn.rs:695-697 grace → cleanup; drop tests |
| AC-R16 | pass | Shutdown → `cleanup` at once, ladder ≤ ~6 s; `pty_seventeenth…` / `drop_shutdown…` |
| SEC-R4 | pass | no socket/bind/listen/FIFO call in pty.rs/procs.rs (grep empty) |
| SEC-R18 | pass | argv only, tool enum, absolute PATH entries, `/bin/sh` fallback in hello.rs:18, `dir_beneath` (openat2 BENEATH / NOFOLLOW walk) |
| SEC-R19 | pass (server filter) | `child_env` / `client_var_allowed`; TERM forced; agents lose relative PATH entries |
| SEC-R20 | fail | setsid, subreaper and ladder are in place, but the session record can target a reused session id (finding 2) and adopted session members are never reaped (finding 1) |
| SEC-R29 | pass | `Slot` cap 16, initial credit 262144 gating reads, 1 MiB input queue → Busy + close |
| BASE-1 | pass | only the 4 board files changed |
| BASE-3 | pass | red proofs M1–M8 listed with failing tests |
| BASE-4 / BASE-25 | pass | notes carry the guard as written, test counts, clippy through run-heavy |
| BASE-9 | pass | log events carry ids and sizes only; errors carry no paths |
| BASE-16 | pass | `find_tool` repeats a private helper from another crate; the reason is stated in the Reuse table |

CHANGES_REQUESTED

## Re-review — fix round 1 (uncommitted diff on 560476b)

### Files read
- `crates/vr-server/src/procs.rs` — read (whole round diff)
- `crates/vr-server/src/pty.rs` — read
- `crates/vr-server/src/main.rs` — read
- `crates/vr-server/tests/conn.rs` — read (core-limit expectation, a rider of finding 3)
- `crates/vr-server/tests/pty.rs` — read (the 3 new tests and the login-test change)

### Earlier findings
- Finding 1 (zombie leak) — **fixed.** `reapable` now takes zombies that are the helper's own children, belong to a tracked session and are not its leader (neither a `sessions` key nor in `LEADERS`). Reaping goes through a pidfd checked by start time, then `waitid(P_PIDFD, WNOHANG)`. git children sit in untracked sessions of their own, and a git child whose pid equals a stale session id is excluded by the leader-key rule, so vr-git's own `wait` keeps them. The reap runs only after `record`, so stale ids are already forgotten by then.
- Finding 2 (CWE-283, stale session ids) — **fixed.** Every scan (ticker, pass, wait, tick) calls `forget_ended`, which drops an exited session once no process holds the id or the leader's pid shows a different start time. `Scope::Tab` matches only ids that are still tracked, a reused id is re-rooted in `track_in`, and the ticker keeps scanning when no PTY is open. The kernel cannot hand out the id again while a member or zombie still holds it.
  - Residual case: the whole pid space wraps within one 2 s scan, and the other program's leader has already exited by the next scan. That needs more than `pid_max` forks in 2 s. **Accepted.**
- Finding 3 (umask) — **fixed.** `harden` returns the old umask, `main` stores it in a `OnceLock`, and `pre_exec` restores it (async-signal-safe, no allocation). `RLIMIT_CORE` now sets only the current limit. Covered by the umask/core test with a starting umask of 027 and the conn.rs update.
- Finding 4 (no waiter thread) — **fixed.** The child sits in a `held` slot; `abandon` runs the SIGKILL pass, then `child.kill()` and `wait`. The leader is still an unreaped zombie at that point, so its pid cannot have been reused.

### New paths checked
- **No new way to signal a session this connection did not start.**
  - `Scope::All` adds only `known` entries (pid and start time recorded from our trees, including `NO_ROOT`).
  - `Scope::Tab` on a forgotten id matches nothing.
  - The adopted sweep is unchanged.
  - Lock order stays inner → `LEADERS` (ticker, `current`, `reap`).
- **Tab ladder during cleanup:** `current` returns `None`, so the tab hands over to cleanup's own ladder.
- **Ticker:** starts and stops under the lock, and does its scan outside it.
- **Deadline ladder:** SIGKILL lands at t0 + 5 s, and the sweep keeps going for at least 250 ms after it.
- **Stated limit, accepted:** an orphan adopted before any scan saw its parent chain ends at connection cleanup, not at tab close. Closing that gap would need a per-tab marker in the child env, which is a change to the SEC-R19 env contract. That is the leader's call; it is not a defect.

No new findings.

## Rule check R11 (round 1)
| Rule | Result | Evidence |
|---|---|---|
| AC-R9 | pass (server part) | tab close covers the session plus recorded descendants (`pty_tab_close_ends_recorded…`); a cwd inside a workspace root waits for R10b |
| AC-R10 | pass | code path unchanged |
| AC-R15 | pass | drop path unchanged; the ladder now runs on deadlines |
| AC-R16 | pass | Shutdown ladder ≤ 6 s from t0; `pty_seventeenth…` |
| SEC-R4 | pass | no socket or FIFO API added |
| SEC-R18 | pass | spawn path unchanged apart from the umask |
| SEC-R19 | pass (server filter) | env filter unchanged |
| SEC-R20 | pass | `forget_ended` plus start-time check, session-member zombies reaped through pidfd, abandon reaps the leader; residual pid-wrap case accepted |
| SEC-R29 | pass | caps unchanged |
| BASE-1 | pass | the round changes main.rs and tests/conn.rs, both riders of finding 3 (reason given in the notes) |
| BASE-3 | pass | red proofs F1, F1u, F2, F2b, F3, F3b, F4 and the QC mutation, each failed its test |

APPROVED
