# Review: hot-upgrade plan rev 1 (02_plan-hotup.md + 02_threat-model-hotup.md)

Reviewer: plan reviewer. Checked against `src/main.rs`, `src/detach.rs`, `src/session.rs`, `src/recovery.rs`,
`crates/vr-term/src/terminal.rs`, `src/ai/spawn.rs`, `src/orch/{mcp,watchdog,shim,runtime}.rs`,
`crates/vr-git-write/src/cmd.rs`, `scripts/install.sh`, crossterm 0.29 `terminal/sys/unix.rs`, and user rules up to
USER-13.

Overall: the core mechanism is sound on Linux. execve keeps the pid, flock locks (`File::try_lock` = flock in session.rs,
`rustix::fs::flock` in store/heavy) travel with the open file description, shimmed children clear PDEATHSIG, and
`wait_loop` already waits with `NOWAIT` so a held status lock keeps the zombie. The problems are in the failure paths
around the keeper, the stale-snapshot fallback, missing owners for rollback and for app/editor state, and USER-13.

## Blocking findings

**B1. The fallback re-adopts a stale snapshot after the new image has already used live I/O.**
Step 11 re-execs the old binary on any `Err`/panic "until ACK2" (30 s), and the old binary adopts the same blob again
from the keeper. By then the new image has started reader threads that took bytes out of the PTY masters and parsed
them into *its* Term. MCP connection threads may have read a frame and run the tool. Worker readers may have recorded
lines on the board. Waiters may have reaped a child, and the user may have typed into editors.
Failure scenario: 20 s after the switch, a panic in a render path triggers the fallback. The old binary shows each
terminal's grid as it was before the exec, so 20 s of output is gone. A `spawn_agent` the new image ran gets no reply,
the leader retries, and a second worker starts. A shell that exited and was reaped then fails SEC-H5 (`ppid ==
getpid()`), and under SEC-H4/H5 "any mismatch refuses the whole adoption", so the fallback image itself refuses.
Nothing defines what happens after that. Text typed in the 20 s is lost because the durable copy was taken before the
exec, which breaks AC-H12 "no unsaved text is lost".
Required:
- Define a **commit point**: everything is validated and built with no thread started, no fd read and no child reaped.
  The fallback applies only before that point. After it, an `Err` or panic goes the crash/rescue route, or (better) a
  fresh freeze of the live state.
- State what the fallback image does when its own adoption fails. Per-entry skip with a notice, never a whole refusal
  that leaves nothing running.
- Make ACK1 = commit point, not "first frame".

Resolved (rev 2): new-side phase V validates and builds everything with no thread started, no adopted fd read, no child reaped and no frame drawn; ACK1 = commit point, sent right before `start()` of every module (Flow 11–13). The fallback applies only in phase V; after ACK1 a failure is an ordinary crash (panic hook writes live recovery; holder RESCUE with fds only and a missing-output marker), never a re-adoption of the stale blob. The fallback image adopts per entry (skips named in one notice); only an unparsable blob makes it start normally with recovery. The durable copy is refreshed every 2 s of edit idle during settle, so AC-H12 now reads "no unsaved text older than 2 s is lost". SEC-H4/H11 updated; HU-4b2/7/14b/14c verify it. D115-1, D115-2.

**B2. A normal quit, restart or second upgrade before ACK2 looks the same as a crash to the keeper.**
The keeper watches the old pid's pidfd and goes to RESCUE when it fires before ACK2. Failure scenario: the user upgrades
and quits vr-ide 10 s later (or `event_loop::exit_with` ends the process after SIGTERM). The pidfd fires. In window mode
the keeper execs `--handoff-rescue` and a window the user just closed comes back. In --tui it prints the rescue hint
over the shell prompt and keeps the PTY masters and the orchestrator/session flocks for 10 minutes, so the next vr-ide
cannot take `session.lock` and becomes a viewer.
AC-H13 (A→B→C→C') does the same thing: a C upgrade started inside B's settle window spawns a second keeper while the
first still holds duplicates, and the first one's pidfd never fires, so its 10-minute timer is all that ends it.
Required:
- Send an explicit `QUIT`/`RELEASE` message from every exit path (exit, exit_with, the SIGTERM default) before the
  process ends.
- Refuse a new upgrade until ACK2 (a defer reason), or have the new keeper take over and release the old one.
- Add a test for each case.

Resolved (rev 2): RELEASE is sent to a live holder from `event_loop::exit`, `exit_with`, the SIGTERM path, a normal return from `main` and the v0 restart (also by the fallback and rescue images); the holder then closes everything and exits with no rescue (Flow 15, SEC-H8). A trigger before ACK2 is held by the defer reason "previous upgrade settling" (registry guard owned by HU-14b), so A→B→C→C' runs each step after the previous ACK2 (AC-H13). Tests in HU-2 (RELEASE → no rescue) and HU-14b (quit before ACK2 sends RELEASE), fault cases in HU-17. D115-3.

**B3. If the keeper dies before the new image has received the fds, every terminal and AI session is lost, and the plan
gives no outcome for it.**
The old image's copies are CLOEXEC and close at exec, so from step 8 until the receive in step 10 the keeper holds the
only copy of every PTY master, pipe, listener and lock. AC-H12 lists "keeper killed" as a fault to inject but states no
expected result. The keeper is also easy to kill:
- In --tui it is spawned in vr-ide's process group and session, with the tty on fds 0-2. Closing the terminal window
  sends SIGHUP to both.
- `pkill vr-ide` matches it.
- OOM picks it because it holds the whole blob, possibly hundreds of MB (R4).
Failure scenario: the user closes the terminal tab right as ctrl+f10 runs. SIGHUP kills the keeper during WAIT_ADOPT.
The kernel closes the last master of every shell and every shell and claude session gets SIGHUP. Every Terminal is gone
with no notice, and the durable copy saves only buffers.
Required:
- Spawn the keeper with `setsid`.
- Ignore HUP/INT/TERM/QUIT/PIPE in the keeper until ACK1.
- Give it a distinct comm/argv so a broad pkill is less likely to hit it.
- Send the blob after the fds, or cap the keeper's memory, so the fds are not lost to an OOM caused by the blob.
- Write the AC-H12 expected outcome for "keeper killed before ACK1" (the new image detects ECONNREFUSED or a short
  receive → notice, buffers from the durable copy, honest loss report), and test it.

Resolved (rev 2): the keeper is now the "handoff holder" (N16): spawned with `setsid`, fds 0-2 on /dev/null, comm/argv0 `vrh-hold`, HUP/INT/QUIT/PIPE ignored for life and TERM until ACK1, not dumpable, no core; fds are sent before the secrets and the blob, total blob cap 128 MiB (SEC-H10, HU-2). Outcomes written in "Holder lost" and AC-H12: dead before exec → the old image resumes; dead after exec before the receive → normal start in the same pid (frontend from argv, N2), session.toml + durable copy as recovery, orphan shim groups ended so no worker runs untracked, normal crash reconcile, honest loss notice (HU-14b, tested); dead after ACK1 → notice only. D115-5.

**B4. Rescue hands every PTY master to any same-user process, including agents and workers (in scope per the threat
model).**
In --tui the keeper "waits for `vr-ide --rescue` on its socket". That caller is a new process with an unrelated pid, so
SEC-H3's "served only when pid == the old pid" cannot apply and the plan defines no other check. The nonce is in the
socket file name, so any process that can list the 0700 run dir has it. That includes claude sessions and team workers
in another vr-ide window, which run as the same uid. The threat model names exactly these children as unintended fd
receivers.
Failure scenario: the --tui IDE crashes. Within the next 10 minutes a worker in another window runs `vr-ide --rescue`
(a prompt injection, or just trying the command the hint printed in scrollback). It receives the masters of the user's
shells, including a root `sudo -s` tab, and can type into them.
Required, as a SEC-H item with proof tests:
- Bind rescue to the original controlling tty: record the tty's `st_rdev` at freeze. The caller's fd 0 must be that tty
  and the caller must be its foreground process group (`tcgetpgrp(tty) == getpgid(caller)`).
- Refuse callers that carry `VR_IDE_TEAM_TOKEN`/`VR_IDE_*` markers, or that have a vr-ide-managed pid among their
  ancestors.
- Write the rescue-session rules into SEC-H3 instead of the pid rule.

Resolved (rev 2): new SEC-H17 (referenced from SEC-H3): a rescue caller is served only when SO_PEERCRED uid matches, `/proc/<peer>/stat` `tty_nr` equals the tty recorded at freeze and `tpgid == pgrp` (foreground group of its controlling tty, read from the kernel, not fakeable by a worker), no ancestor up to pid 1 is a vr-ide process, and its environ has no `VR_IDE_TEAM_TOKEN`/`VR_IDE_*` child markers; one session, 10 minutes. The nonce is no longer in the socket name (`handoff-<pid>.sock`), so it is a real secret for adopt sessions. Window-mode rescue has no client. Built in HU-2 (peer checks) and HU-15 (proof tests); spike HU-S2b checks the /proc fields. D115-6.

**B5. Rollback (step 9a "unfreeze") has no owner.**
The module contracts are `freeze`/`adopt` only. `Terminal::freeze` stops the reader, stops the writer, holds the waiter
under the status lock and dups the master. HU-14a's verify, "each pre-exec failure resumes with terminals, MCP and
workers intact", needs every module to resume in place, but no row from HU-4b, 7, 8a, 8b, 9, 10, 11 or 12a builds or
tests that.
Failure scenario: the probe refuses the build. The driver "unfreezes", but terminal readers are still paused and the
status lock is still held. The UI hangs on the first snapshot (`term()` waits behind the lock), or a shell's exit is
never reported. Worker readers stay stopped and the worker blocks on a full stdout pipe.
Required:
- Add `thaw_in_place` (or `resume`) to every module contract in the Architecture.
- Test it in that module's row (freeze → resume → same behaviour as before).
- Specify that freeze holds no `MutexGuard` across event-loop iterations (use a flag plus a wake, not a held lock).

Resolved (rev 2): every module contract is now a `freeze` / `resume` / `adopt` triple (Architecture); step 9a calls every module's `resume`. Freeze uses flags plus a wake, never a guard held across ticks (Flow 4, HU-4b1). Each freeze row (HU-4b1, 5, 6, 7, 8a, 8b, 9a, 10, 11, 12a, 20) tests freeze → resume → same behaviour (task-board header rule and each verify note); HU-14a tests every pre-exec failure resumes.

**B6. No task owns app and editor-view state or the new-image App construction (AC-H4).**
HU-5 freezes `Document` only. HU-6 covers `session.rs` Keeper/recovery, and HU-11 covers terminal tabs. AC-H4 also needs
cursor and selections, scroll, read/edit mode, active tab, explorer state, find/replace/search queries, the commit
message draft, and closing transient popups. These live in `app.rs`, `workspace.rs`, `app_workspace.rs` and `ui/*`,
and no row lists those files. HU-14b's "adoption order" must also build an `App` without `App::load_workspace`'s fresh
starts, then restart what is not adopted (`start_watcher`, `watch_root`, `start_index`, `start_git`,
`remember_workspace`), and no row says how.
Failure scenario: the switch works and every buffer is byte-identical, but every editor opens at line 1 with no
selection and the commit draft is gone. AC-H4 fails at QC with no row to send it back to.
Required: add a row (for example HU-20: app/workspace/editor-view freeze/adopt + App-from-handoff constructor; files
`app.rs`, `app_workspace.rs`, `workspace.rs`, editor view state). HU-14a and HU-14b depend on it.

Resolved (rev 2): new row HU-20 (`src/app_handoff.rs`, `app.rs`, `app_workspace.rs`, `workspace.rs`, `commands/{find,search,explorer}.rs` accessors): editor views, tabs per pane, explorer, find/search/replace queries, layout, popups closed, and `App::from_handoff` that skips fresh loads and starts `start_watcher`/`watch_root`/`start_index`/`start_git`/`remember_workspace` after commit. HU-14a depends on it (HU-14b through HU-14a). Checked in the code: vr-ide has no commit message box (vr-git-write is used only by orch), so the draft is dropped from AC-H4.

**B7. The orphan reaper as described breaks every new child's wait.**
Step 13 says orphans of the old image "are reaped by an orphan reaper that never touches an adopted pid". The old image
keeps no registry of in-flight short-lived children: git, index, search and ssh are spawned with `std::process::Command`
from many threads. The easy way to write the reaper is `waitpid(-1)`/`P_ALL`.
Failure scenario: the reaper reaps a `git status` the *new* image just spawned. `Child::wait()` in vr-git returns ECHILD
and the git panel shows an error. Terminal `wait_loop` does `waitid(NOWAIT)` and then `child.wait()`, and gets -1 as
the exit code of a shell started after the upgrade.
Required:
- At the top of the `--handoff` branch, before any thread or child, list `/proc/*/stat` with `ppid == getpid()`.
  Subtract the adopted pids and the keeper, and record (pid, start time).
- Reap only those pids, one `waitpid(pid)` each.
- Test: a child spawned after adoption keeps its own status.

Resolved (rev 2): Flow 10 and 16 and SEC-H5: the orphan list (pid, start time, is-shim) is taken at the top of the `--handoff` branch before any thread or child; adopted pids and the holder are subtracted; `reaper.rs` (HU-14b) calls `waitpid(pid)` per recorded pid with the start time re-checked, never `waitpid(-1)`/`P_ALL`. HU-14b verify: a child spawned after adoption keeps its own status.

**B8. Quiesce misses overdue MCP calls and orch git writes outside the named defer reasons.**
`mcp.rs` `run_bounded` lets a call thread keep running after `CALL_LIMIT` (50 s), up to 16 overdue threads. Quiesce waits
only for "in-flight calls (≤ call limit)". vr-git-write children are spawned with PDEATHSIG=KILL (`vr-git-write
cmd.rs:196`) by `orch/lifecycle.rs`, `tools.rs` and `merge.rs`. Only "merge job" and "UI git write" are defer reasons.
Failure scenario: an overdue `spawn_agent` thread has created the worktree but not registered the worker when execve
kills the thread. The worker's shim is running but appears in no frozen section, so it is never adopted and no row tracks
it. Or a lifecycle `git worktree add`/commit child, forked by a non-main thread, gets SIGKILL from PDEATHSIG when exec
ends that thread, leaving `index.lock` behind and the next worker spawn fails.
Required:
- A single in-flight counter over every vr-git-write call and every MCP call thread, overdue ones included.
- "Overdue/in-flight orch work" as a defer reason, with a test that injects an overdue call.

Resolved (rev 2): one in-flight registry `handoff::inflight` (real code in HU-1): guards carry a defer reason; every MCP call thread holds one for its whole life, overdue ones included (HU-7); every vr-git-write call in `orch/{lifecycle,tools,merge}.rs`, a whole merge job and a team account switch hold one (HU-9b); quiesce passes only at zero (`try_close`), after which `enter()` blocks until resume, and every call site enters before any side effect. Tests: injected overdue call (HU-7), vr-git-write and merge job (HU-9b), blocked enter made no change (HU-1, HU-9b). R1 updated.

**B9. USER-13: several steps leave to the user decisions that code can make.**
USER-13 makes vr-ide code the primary decision maker. These steps break it:
- **D-H1 default `upgrade.auto = notify`.** Code already knows every defer reason, idleness, IME and login prompts, and
  can tell from the probe whether a build is compatible and newer. Make `auto` the default when the probe passes, the
  build is not older (see N5), no defer reason holds, and no tier-B window would lose PTYs. Keep a notice saying it
  happened. `notify`/`off` stay as settings.
- **"Upgrade anyway" cancels a merge job.** The user is asked to choose between losing a merge and waiting. Code can
  simply wait for the job to finish (it is bounded) and then upgrade. Drop the button, or keep it only as an explicit
  palette command.
- **D-H2 tier B "after confirmation".** Code can decide this: upgrade a tier-B window by itself when no remote terminal
  has a foreground job other than its shell (`foreground_pgid == shell pid` via the remote control). Otherwise defer, and
  name the busy terminals in the status line instead of asking.
- **--tui rescue needs the user to type `vr-ide --rescue` within 10 minutes.** Make the next plain `vr-ide` (or
  `vr-ide --tui`) started from the same tty find the live keeper and rescue by itself, under the B4 checks. Keep the
  flag only as an alias.
- **"Restart With Session Restore" is manual even when nothing would be lost.** When the format is incompatible and no
  terminal has a non-shell foreground job, no worker or heavy run is live, and no AI session is mid-turn, code can run
  the v0 restart itself at the next idle moment. Ask only when a running job would die.
Required: rewrite D-H1/D-H2 and the steps above as code rules, and add them to AC-H2/AC-H8/AC-H12.

Resolved (rev 2): "Code rules" section + `handoff/policy.rs` (pure decision function, HU-16, table-tested): default `upgrade.auto = auto` (probe passes, not older, no defer reason, 5 s idle, no IME, no login prompt, no busy tier-B window), notice after; `notify`/`off` kept. "Upgrade anyway"/merge cancel dropped: a merge defers and the upgrade runs when it ends. Tier B upgrades by itself when every remote terminal's foreground job is its shell (existing remote `foreground()` link query) and remote AI sessions are quiet ≥ 10 s, else defers naming the busy terminals. --tui rescue: the next plain `vr-ide` on the same tty rescues by itself under SEC-H17; `--rescue` is an alias. v0 restart runs by itself in `auto` when no terminal has a non-shell foreground job, no worker/heavy run is live and AI sessions are quiet ≥ 10 s. AC-H2/AC-H8/AC-H11/AC-H12 rewritten. D115-7..10.

**B10. Some rows are oversized; split them.**
- **HU-9:** `runtime.rs` (3070 lines), `tools.rs` (5882) and `merge.rs` (1887), plus an e2e test, in one M row. Split
  into HU-9a (runtime/boards/lock freeze-adopt, no reconcile for adopted rows) and HU-9b (tools: ask_user carry,
  `wait_agents` early return, merge/overdue defer from B8).
- **HU-13:** two frontends in four files across two crates. Split into HU-13a window (geometry, clipboard re-own) and
  HU-13b --tui (already-entered start, termios from N1, keyboard flags).
- **HU-14b:** the whole new-side adopt driver, ACK protocol, orphan reaper (B7), fallback with commit point (B1) and the
  main.rs branch. Split into HU-14b (adopt driver, ACKs, reaper) and HU-14c (fallback + failed builds).
- **HU-4b:** `terminal.rs` is already 1217 lines. It needs a raw-fd master backend in place of portable-pty's
  `Box<dyn MasterPty>`, which has no from-raw-fd constructor; reader/writer pause and resume (B5); two waiter kinds;
  and adopt. Split into HU-4b1 (raw master backend + pause/resume in place) and HU-4b2 (adopt: parent and non-parent
  waiters, SIGWINCH).
Fix the Order and critical path to match.

Resolved (rev 2): HU-9 → HU-9a (runtime/boards/lock) + HU-9b (tools/merge/lifecycle: ask_user, wait_agents, registry guards); HU-13 → HU-13a (window) + HU-13b (--tui, termios N1, input N15); HU-14b → HU-14b (phase V, ACKs, RELEASE, reaper, lost-holder path) + HU-14c (fallback, per-entry mode, failed builds); HU-4b → HU-4b1 (raw-fd master backend in new `vr-term/src/master.rs` + pause/resume) + HU-4b2 (adopt, waiters, SIGWINCH). HU-16 grew to M (policy). Order and critical path rewritten (HU-1 ∥ HU-S3 → HU-4a → HU-4b1 → HU-4b2 → HU-11 → HU-10 → HU-14a → HU-14b → HU-14c → HU-15 → HU-17 → HU-18).

## Non-blocking findings

**N1. The --tui terminal is left raw after the upgraded vr-ide quits.**
crossterm 0.29 keeps the pre-raw termios in a private static, `TERMINAL_MODE_PRIOR_RAW_MODE`. In the new image it is
`None`, so `disable_raw_mode` does nothing. If the new image calls `enable_raw_mode` on the already-raw tty, it saves
the *raw* termios as the original.
Scenario: the user quits after an upgrade and the shell prompt has no echo and no line editing.
Fix:
- Capture the termios in `frontend::enter_terminal` before entering raw mode, carry it in the frontend section, and
  restore it with rustix on exit.
- Order the panic hook so the fallback exec (main thread) runs *before* `restore_if_entered`. Otherwise the fallback
  image "takes the terminal as entered" when it has just been left.

Resolved (rev 2): HU-13b captures termios in `enter_terminal` before raw mode, carries it and restores it with rustix on exit, and never calls `enable_raw_mode` on the already-raw tty (AC-H9); HU-6 orders the hook point so the phase-V fallback exec runs before `restore_if_entered`.

**N2. The `--handoff` branch must bypass the launch logic in main.rs.**
With argv `[argv0, "--handoff"]` the `--tui`, `--foreground`, `--session` and `--detached-window` flags are gone.
`detach::wanted(..., on_terminal())` is true for a `--foreground` window started from a shell, so it would run
`leave_terminal` and fork a *new pid*. `detach::is_child()` becomes false, which changes
`LoginPath::for_launch(is_child() || on_terminal())`, so agents get a different PATH after the upgrade.
Fix: the frontend kind, the detached flag and the resolved login PATH come from the blob. The branch runs before
`take_child_flag`/`choose_ui`/`wanted`.

Resolved (rev 2): the `--handoff` branch runs before `take_child_flag`, `choose_ui`, `detach::wanted`; frontend kind and detached flag travel in argv (`--frontend=…`, `--detached`, so they survive a lost holder), the resolved login PATH in the blob (Flow 3 and "New image", HU-1 dispatch, HU-14b).

**N3. Detection fires before install.sh has finished.**
install.sh renames the binary at `cargo install` and only *then* copies or removes the helpers in
`share/vr-ide/server/<triple>/` ("a helper left by an earlier install … would block every connect").
Scenario: the notice or auto mode upgrades within the 1 s debounce. A tier-B window reconnects right away and finds the
old helper's hash, so the connect fails.
Fix: only treat the build as ready once the helper files match the new build's manifest, or after a quiet period with
no writes in `bin/` and `share/vr-ide/`. Or have install.sh touch a "done" marker last, and watch that.

Resolved (rev 2): ready rule in Detection: install.sh writes `share/vr-ide/install-done` (build id) last (HU-3 adds the line); a plain `cargo install` is ready after 10 s with no write under `bin/` and `share/vr-ide/`. HU-S1 confirms the write order. D115-17.

**N4. HU-19's list of `current_exe()` callers is incomplete.**
It also needs:
- `orch/runtime.rs:129` (`worker_env.vr_ide`: a runtime started after install hands workers "… (deleted)")
- `window_frontend.rs:510` (the menu entry path)
- `main.rs:217` (`leave_terminal`, harmless at start, but list it)
Add a grep-based test that `current_exe()` is used nowhere outside the start-up capture.

Resolved (rev 2): HU-19 now covers `orch/runtime.rs` worker_env, `window_frontend.rs` menu entry and `main.rs` leave_terminal (1 line each) plus a grep test in `place_audit_tests.rs`; HU-9a, HU-10, HU-12b and HU-13a depend on HU-19 for the shared files.

**N5. Downgrades and builds from another checkout.**
The candidate checks accept any user-owned file, and only a newer *major* is refused. An older build installed from
another branch or from crates.io would be offered, and under B9 taken automatically.
Fix: the probe's version and build id are compared. Auto mode never goes to an older version; notify mode says
"older build".

Resolved (rev 2): HU-3 compares version and build id; auto never takes an older build, notify says "older build" (Detection, AC-H1, SEC-H6, policy in HU-16). D115-18.

**N6. SEC-H4's PTY master check is weak.**
"A character device of the ptmx driver" also matches a fresh, unrelated `/dev/ptmx` open.
Fix: record the pts number (`TIOCGPTN`) at freeze and compare it on adopt. TIOCGPTN also proves the fd is a master.

Resolved (rev 2): SEC-H4 PTY master = `TIOCGPTN` succeeds and equals the recorded pts; `FrozenTerm` carries `pts` (HU-4b1), validation in HU-2 `fds.rs`, unrelated `/dev/ptmx` test in the SEC-H4 proof.

**N7. Keeper and adopter hardening.**
The keeper holds MCP tokens and buffer text.
Fix: `PR_SET_DUMPABLE 0` and `RLIMIT_CORE 0` in the keeper, so a crash core under systemd-coredump does not put them on
disk. Add this to SEC-H10.

Resolved (rev 2): SEC-H10 and HU-2: `PR_SET_DUMPABLE 0`, `RLIMIT_CORE 0` in the holder, proof via `/proc/<holder>/status`.

**N8. Fence policy for the durable copy is not stated.**
SEC-H1 writes "modified buffers" locally, and SEC-H16 says remote adoption never touches the local disk with server
paths. Neither says whether a remote window's unsaved buffers, which are server content, go into the local durable
copy, or how they reopen as recovery without a local path.
Fix: state it, and test it in HU-6/HU-12b.

Resolved (rev 2): unsaved remote buffers go into the durable copy under the existing remote recovery place key (`recovery::place_prefix`) and reopen only in a window connected to that place, never as a local path (Remote windows, SEC-H1, SEC-H16); tested in HU-6 and HU-12b. D115-15.

**N9. `VR_IDE_HANDOFF` must never be set with `set_var`.**
Both the old-side exec and the fallback must pass it in an explicit envp to `execveat`. `set_var` in a multithreaded
process races, and a child forked by another thread meanwhile (git, index) inherits the socket path and nonce.
Fix: a SEC-H3 proof line.

Resolved (rev 2): explicit envp only, never `set_var`, for the old-side exec and the fallback (Flow 3, SEC-H3 with a proof line for a child forked during exec); HU-14a and HU-14c verify it.

**N10. Exec only from the thread-group leader.**
Execve from a non-main thread makes the old leader exit inside `de_thread`. That sends PDEATHSIG to the leader's
children, and spike HU-S2 tests only the main-thread case.
Fix: assert `gettid() == getpid()` in exec.rs and fallback.rs. The panic hook is already main-only (`recovery.rs`
`install_hook_for`), so a panic on another thread must ask the main thread rather than exec.

Resolved (rev 2): "Why execve in place works" and SEC-H3: `gettid() == getpid()` asserted in exec.rs (HU-14a) and fallback.rs (HU-14c); a panic off the main thread asks the main thread.

**N11. The keeper's duplicates delay releases for up to 30 s.**
Its copies of locks, listeners and masters during settle block more than worker stdin (R9):
- The team stops and the orchestrator lock is not freed.
- An AI tab closes and the account hold stays, so a removal is refused.
- The team stops and the MCP listener still accepts into a backlog nobody serves.
Fix: generalise the drop-fd request to every fd the new image closes before ACK2.

Resolved (rev 2): every adopted fd is an `AdoptedFd` whose drop asks the holder to drop its duplicate before ACK2 (holder step 5, R9, SEC-H8, AC-H10; HU-2 builds it and tests it).

**N12. Some verify notes cannot be checked as written.**
- AC-H5 `seq 1 300000 … every number exactly once` cannot be read from a 10 000-line scrollback. Verify through a file
  or a checksum the test reads from the stream.
- AC-H9 "focus kept" and "same position" cannot be met on Wayland without xdg-activation, and clients cannot set their
  position there. Scope AC-H9 to X11 or state the Wayland outcome.
- HU-17 has no window-mode e2e; AC-H9 rests only on HU-18 manual QC. Add at least an `Xvfb` smoke run, or accept it as
  REAL-only.

Resolved (rev 2): AC-H5 is verified through a debug-only byte tap checksum (HU-4b1/4b2); AC-H9 is scoped to X11 with the Wayland outcome stated (size + maximized kept, position/focus from the compositor); window mode is REAL-only in HU-18, no Xvfb run. D115-13.

**N13. Dependency fixes.**
- The critical path lists HU-2 → HU-4a, but HU-4a does not depend on HU-2.
- HU-4b also needs HU-S2 (waitid after exec, zombie retention).
- HU-14a's defer predicates (pending local/remote saves, remote connect, project replace, UI git write, USER-7 switch,
  B8 counter) live in their owning modules, outside HU-14a's Files. Assign each predicate to its owning row, or list
  the files.
- HU-S2 bundles seven experiments that gate HU-2 and HU-8a. Consider splitting it so HU-2 can start sooner.

Resolved (rev 2): critical path no longer has HU-2 → HU-4a; HU-4b2 depends on HU-S2b; defer predicates are assigned to their owning rows through `handoff::inflight` (Notes list); HU-S2 split into HU-S2a (exec mechanics, gates HU-2) and HU-S2b (children across exec, gates HU-4b2, HU-8a, HU-14b).

**N14. Quiesce bounds.**
With `CALL_LIMIT` at 50 s, "Upgrading… waiting for …" can last almost a minute.
Fix: set an overall quiesce timeout (for example 10 s). Code then unfreezes and retries at the next idle moment (B9),
instead of holding the UI.

Resolved (rev 2): overall quiesce limit 10 s; on timeout every module resumes and code retries at the next idle moment (Flow 3, HU-14a test). D115-14.

**N15. --tui input bytes that crossterm has already read are lost.**
crossterm's internal buffer may hold a partial escape sequence or queued events at exec.
Fix: freeze the input side only after a poll shows no pending event, or carry the parsed events.

Resolved (rev 2): --tui input is frozen only after a poll shows no pending event (Flow 4, HU-13b test; HU-S5 checks crossterm's buffer).

**N16. Naming.**
`session::Keeper` (session.rs:624) and the handoff "keeper" process share a name. HU-6's "Keeper freeze" will be
misread. Rename one of them in the plan (for example "handoff holder").

Resolved (rev 2): the process is the "handoff holder" (`vr-ide handoff-hold`, `holder.rs`, comm `vrh-hold`) everywhere in the plan and threat model; `session::Keeper` keeps its name. D115-12.

Verdict: CHANGES_REQUESTED

Rev 2 (planner): every blocking and non-blocking finding has a "Resolved (rev 2)" line above; plan and threat model updated, choices recorded as D115 in decisions.md. Ready for re-review.

## Re-check (rev 2)

I re-checked plan rev 2, threat model rev 2 (including SEC-H17) and D115-1..18 against the code: `main.rs`,
`detach.rs`, `app.rs` `load_workspace`, `ai/changes.rs` `sweep`, `orch/mcp.rs` `run_bounded`,
`window_frontend.rs` signal setup, and alacritty_terminal 0.26 `term/mod.rs`.

### Blocking findings, rev 1

- **B1 resolved.** Phase V (validate and build; no thread, no read of an adopted fd, no reap, no frame) followed by
  ACK1 as the commit point gives the fallback an exact blob. After ACK1 a failure goes to rescue with a missing-output
  marker, which is honest. The 2 s durable refresh bounds text loss. One leftover is listed as N-R5.
- **B2 resolved.** RELEASE is sent from every exit path, and "previous upgrade settling" is a defer reason. One gap,
  listed as N-R6: --tui has no SIGTERM/SIGHUP path.
- **B3 resolved.** The holder is hardened, fds are sent before the blob, and every holder-lost stage has an outcome and
  a test.
- **B4 resolved.** `tty_nr` + `tpgid == pgrp` is read from the kernel, and a worker cannot obtain that controlling tty.
  The nonce is out of the socket name. Two refinements are listed as N-R3 and N-R4.
- **B5 resolved in the contract.** Every module has a freeze/resume/adopt triple, every freeze row has a resume test,
  and freeze uses flags plus a wake. HU-4a's mechanism is not feasible as written; see N-R1.
- **B6 resolved.** HU-20 is added, and dropping the commit draft is correct: vr-ide has no commit box.
  - `load_workspace` already spawns `vr-ai-sweep`. That is harmless in phase V because the changes locks arrive first
    and stay held.
  - HU-20 touches 7 files. That is acceptable only if the 4 accessor files get one-liners. Otherwise split it into
    `freeze` and `from_handoff`.
- **B7 resolved.** The orphan list is taken first, and each orphan is reaped with its own `waitpid(pid)`.
- **B8 resolved.** One registry covers every MCP call thread (overdue ones included), every vr-git-write call, and
  merge jobs. `enter()` is called before any side effect.
- **B9 mostly resolved.** The policy is a pure function, and the default is `auto`. There is no "Upgrade anyway" and
  no confirm prompt. --tui rescue happens on the next plain start. Two of the new code rules are unsafe; see B-R1
  and B-R2.
- **B10 resolved.** The splits are done, and the Order and critical path match the dependencies.

### New blocking findings

**B-R1. The "nothing would die" test lets automatic v0 restart and tier-B restart kill background jobs and shell
state without warning (D115-9, D115-10).**
The rule only checks that each terminal's foreground job is its shell.
Failure scenario:
- A user ran `npm run dev &` or `ssh -fN tunnel &`, or activated a venv or exported variables, in a local or remote
  shell.
- That shell is at its prompt, and its AI sessions have been quiet for 10 s.
- In `auto` mode, a build with a new major triggers the v0 restart, or a tier-B window starts its reconnect.
- The PTY master closes and the kernel hangs up the session, so the background job dies.
- The shell restarts without its environment, its `cd` history and its scrollback.
- No prompt is shown, and the only notice comes afterwards.

Code can see the session, so it can decide this properly:
- The predicate must be "the PTY's session contains only the shell process". Read it locally from `/proc/*/stat`,
  where the `session` field equals the shell pid. For a remote window it needs a remote-side query; if vr-remote has
  none, tier B is never automatic.
- Lost shell state (environment, history) is something code cannot judge. Under USER-13 that is a legitimate case for
  the user, so v0 stays palette-only. This answers the open question in D115-10: keep v0 palette-only. Automatic v0
  is allowed only when there is no terminal at all, or no terminal whose shell has run a command since it started.
- Fix HU-11 (the session-only predicate), HU-12b, HU-16 (policy table cases) and AC-H2/AC-H8/AC-H11.

Resolved (rev 3): v0 is palette-only (Format; AC-H11; HU-16 policy never chooses it); closes D115-10 (D115-19). "Session-only rule" in Code rules: an automatic terminal restart needs the PTY's session to hold the shell alone (no other process, no background job), read locally from `/proc/*/stat` (HU-11 predicate + tests with `sleep 1000 &`). vr-remote has no session query today (`Foreground` gives only the group), so tier B is never automatic unless HU-12a adds one after HU-S4; otherwise it defers with "remote terminals would restart (N)" until `ctrl+f10`/palette (Remote windows, AC-H2, AC-H8, HU-12a/12b/16).

**B-R2. Default `auto` recreates the focused window without a Wayland activation token.**
On Wayland the new toplevel comes from a process with no user input. GNOME and KDE focus-stealing prevention then
shows "vr-ide is ready" instead of focusing it. Rev 2 accepts "focus is what the compositor gives".
Failure scenario: after 5 s without input, the window disappears and comes back unfocused. The user goes on typing,
including a password typed into a terminal tab, and the keys go to whatever window has focus now.
Code can avoid this:
- winit 0.30.13 is already in the tree. Before the exec, the old image calls
  `WindowExtStartupNotify::request_activation_token`.
- The token travels in the blob, and the new window gets `WindowAttributesExtStartupNotify::with_activation_token`.
  This is the standard xdg-activation hand-over.
- If no token arrives within the quiesce limit, or on a compositor without xdg-activation, the policy upgrades a
  Wayland window by itself only while it is unfocused or minimized. Otherwise it defers with the reason "window
  focused".
- Add this to HU-13a (token), HU-16 (policy case) and AC-H9 (focus kept on Wayland when a token was granted).

Resolved (rev 3): "Window rule" in Code rules (D115-20): on Wayland the old image requests an xdg-activation token in quiesce, carries it in the blob and creates the new window `with_activation_token` (HU-13a, now M); without a token a focused Wayland window is never recreated automatically, defer reason "window focused" (HU-16 policy cases); `ctrl+f10` is user input and not held back. AC-H9: focus kept on Wayland when a token was granted.

### New non-blocking findings

**N-R1. HU-4a's "read both grids from a copy of the Term" is not feasible.**
alacritty_terminal 0.26 `Term<T>` is not `Clone`, and `inactive_grid` is private. `swap_alt()` is the only way to
reach the other grid, and it is destructive in one direction: when it enters the alternate screen, it resets the alt
grid (`inactive_grid.reset_region(..)`) and overwrites the primary's `saved_cursor`. A round trip from the alt screen
to the primary and back therefore wipes the visible vim or htop screen, so `resume` would be broken.
Fix:
- When not in the alt screen, the alt grid carries nothing and only the active grid is encoded.
- When in the alt screen, encode the alt grid, swap, then encode the primary.
- `resume` replaces the live Term with one decoded from `EmuState`. This also exercises the decoder on every rollback.
- Rewrite HU-4a's "live Term unchanged" check as "resumed Term equals the frozen one cell by cell", and tell HU-S3.

Resolved (rev 3): Architecture vr-term contract and HU-4a/HU-4b1 rewritten as suggested: active grid only outside the alt screen; inside it alt grid → `swap_alt()` → primary; `resume` swaps in a Term decoded from `EmuState` (decode: primary, enter alt, alt grid, both saved cursors); verify "decoded/resumed Term equals the frozen one cell by cell with an alt screen open". Marked as needing HU-S3 evidence, with a byte-replay fallback design if the public API cannot restore a piece. A rev 3 note for the running HU-S3 is in the Spikes section for the leader to forward (spike row unchanged). D115-21.

**N-R2. The window-mode rescue image inherits the holder's ignored signals.**
SIG_IGN dispositions survive execve. The holder ignores HUP, INT, QUIT and PIPE, and also TERM before ACK1. The
rescued IDE therefore ignores them, and so does every shell or claude it starts afterwards: std `Command` resets only
SIGPIPE. Ctrl+C does not work in new terminals, and shells do not end on the shutdown hang-up. `window_frontend.rs`
`start()` uses a flag handler instead of SIG_IGN precisely to avoid this.
Fix: before the rescue exec, the holder restores SIG_DFL for every signal it ignored and clears its signal mask; or
the `--handoff-rescue` branch does it first thing. Test this in HU-15.

Resolved (rev 3): both: the holder restores SIG_DFL and clears its mask before the rescue exec (HU-2, SEC-H10) and the `--handoff-rescue` branch re-checks first thing (HU-15; test: ctrl+c works in a shell started in a rescued window).

**N-R3. Refused rescue connections must not use up the session limit.**
SEC-H3 allows "at most 3 sessions", and SEC-H17 allows "one rescue session ever". If a refused peer counts, an
in-scope child can connect repeatedly and use up the slot, and the user loses their terminals.
Fix: count only accepted sessions, cap concurrent pending connections, and close each refused peer at once.

Resolved (rev 3): SEC-H3 counts only accepted sessions, refused peers closed at once, pending connections capped (HU-2; test: 10 refused peers do not use up the rescue slot).

**N-R4. The SEC-H17 ancestor rule refuses a legitimate nested start.**
On this project, `vr-ide --tui` is commonly run in a terminal tab of a vr-ide window. The rescuing `vr-ide` then has a
vr-ide ancestor and is refused for ever. The tty and foreground-group binding already excludes every worker and agent,
and the environment check excludes vr-ide children.
Fix: either drop the ancestor rule or narrow it to an ancestor that is a vr-ide-started agent or worker; or make the
hint line say why the rescue was refused.

Resolved (rev 3): the ancestor rule is narrowed to a vr-ide-started AI agent or team worker (shim, worker or AI-session process); a plain shell tab of a vr-ide window is allowed, so a nested `vr-ide --tui` rescues (SEC-H17, Rescue section, HU-15 test). D115-22.

**N-R5. Rescue after ACK1 needs the holder to know which fds were dropped.**
The new image may have closed some adopted fds through drop requests: a tab closed, a worker's stdin, the team
stopped. The rescue image works from the original blob. The holder must mark the dropped indexes so per-entry mode
skips those entries instead of failing SEC-H4 on missing fds. Test this in HU-15.

Resolved (rev 3): the holder marks every dropped index (HU-2) and reports them to the rescue session; the rescue image skips those entries (Rescue section, SEC-H4; HU-15 test: a tab closed before the crash is skipped, not refused).

**N-R6. --tui has no SIGTERM/SIGHUP handler, so RELEASE is never sent on those paths.**
In --tui, closing the terminal or a logout inside the 30 s settle window kills the process with no RELEASE. The holder
then holds session.lock and orchestrator.lock for 10 minutes, and a vr-ide started elsewhere becomes a viewer with no
explanation.
Fix: add a flag handler in --tui that leads to RELEASE, or have the holder see that the recorded tty was hung up
(`POLLHUP` on its tty fd) and release instead of rescuing. A plain start that finds a live holder on another tty should
also name it ("terminals of the crashed vr-ide kept for rescue in <tty> until <time>").

Resolved (rev 3): all three: --tui SIGTERM/SIGHUP flag handler leading to the normal exit path and RELEASE (HU-13b); the holder polls the recorded tty and treats `POLLHUP` then parent death as release (HU-2, SEC-H10); a plain start on another tty names the tty and deadline and starts normally (HU-15).

**N-R7. ACK2 counts event-loop ticks, but the window loop is wake-driven.**
An idle or minimized window may not tick for a long time, so the holder keeps its duplicates and the durable copy
longer than the 30 s the plan assumes.
Fix: define ACK2 as 30 s of wall time measured by a timer wake on the main loop, plus at least one completed frame.

Resolved (rev 3): Flow 14 and HU-14b use exactly that definition; HU-14b test: ACK2 sent on an idle loop with no input.

**N-R8. A plain start that rescues has no rule for its own arguments.**
The plan does not say what a plain `vr-ide <other-folder>` or `vr-ide --session` on the rescue tty does: rescue first
and then open the given folder, or rescue only.
Fix: state the rule (suggested: rescue first, then apply the arguments as an `open`) and test it in HU-15.

Resolved (rev 3): rescue first, then the start's arguments are applied as an `open`; `--session` names are ignored with a notice (Rescue section; HU-15 test `vr-ide <folder>`).

USER-13 overall: the remaining user decisions are notify/off as settings, the --tui rescue start (code cannot take the
tty back from the shell), and v0 kept palette-only under B-R1. Each is a case code cannot decide safely. Everything
else is decided by code.

Verdict: CHANGES_REQUESTED (B-R1, B-R2; both are narrow fixes to policy, HU-11/12b/13a/16 and the ACs)

Rev 3 (planner): B-R1, B-R2 and N-R1..N-R8 each carry a "Resolved (rev 3)" line; the B6 accessor note is applied to HU-20 (one-line accessors or split). Decisions D115-19..22. Spike rows unchanged; notes for the running HU-S3/HU-S4 are in the plan's Spikes section. Ready for re-check.

## Re-check (rev 3)

Scope: B-R1, B-R2, N-R1..N-R8, D115-19..22, and the plan text, threat model and task rows they touch: Code rules,
Remote windows, Flow 14–15, Rescue, SEC-H3, SEC-H10, SEC-H17, HU-2, HU-4a/4b1, HU-11, HU-12a/12b, HU-13a/13b, HU-15,
HU-16, and AC-H2/H8/H9/H11.

### Blocking findings, rev 2

- **B-R1 resolved.**
  - v0 is palette-only (D115-19 closes D115-10).
  - The session-only predicate reads the `session` field from `/proc/*/stat`. The HU-11 tests cover `sleep 1000 &`,
    a foreground job, and a `setsid` child that is correctly not counted, because a hang-up does not kill it.
  - vr-remote has no session query today, so tier B stays manual with a defer reason that gives the count. That is a
    legitimate user decision under USER-13: code cannot see the remote session. HU-12a adds the query only if HU-S4
    shows it fits the helper protocol.
- **B-R2 resolved for Wayland.** The xdg-activation token is requested during quiesce and passed `with_activation_token`.
  Without a token a focused window defers, and ctrl+f10 is not held back. The HU-16 policy table covers both cases. X11
  is still vague; see N-R9.

### Non-blocking findings, rev 2

- **N-R1 resolved.** The swap order is alt grid → `swap_alt()` → primary. `resume` rebuilds the Term from `EmuState`,
  and the check compares the two cell by cell with an alt screen open. There is a byte-replay fallback, pending HU-S3.
- **N-R2 resolved.** The holder restores SIG_DFL and clears the signal mask before the rescue exec. The rescue branch
  re-checks, and HU-15 tests that ctrl+c works.
- **N-R3 resolved.** Only accepted sessions count. One refinement is listed as N-R10.
- **N-R4 resolved.** The ancestor rule and the environment rule now cover agents and workers only. vr-ide sets
  `VR_IDE_TEAM_TOKEN` only for agents and workers, so a nested `--tui` from a shell tab passes both. An agent that the
  user starts by hand in that tty is the user's own process and is out of scope, as before.
- **N-R5 resolved.** Dropped fd indexes are marked and reported to the rescue session, which skips those entries.
- **N-R6 resolved.** --tui now has a flag handler (no SIG_IGN, so children are unaffected). As a second net, the holder
  treats a `POLLHUP` on the recorded tty followed by the old pid's death as a release.
- **N-R7 resolved.** ACK2 is 30 s of wall time on a timer wake, plus at least one completed frame.
- **N-R8 resolved.** A rescuing start applies its own arguments as an `open` afterwards. `--session` names are ignored
  with a notice, and a plain start on another tty names the rescue tty and its deadline.

### New non-blocking findings

**N-R9. The X11 focus hand-over is not specified.**
"On X11 the new window takes focus from the carried state" names no mechanism. mutter and KWin on X11 apply
focus-stealing prevention through `_NET_WM_USER_TIME` and startup-id. A window mapped by a process with no recent user
time can open unfocused, which is the B-R2 scenario on X11.
Fix:
- In HU-13a, either carry the last input timestamp and set `_NET_WM_USER_TIME` on the new window, or use winit's
  StartupNotify activation token, which also works on X11 through `_NET_STARTUP_ID`.
- HU-18 checks on X11 that focus was actually obtained.

**N-R10. The holder can learn when a granted token or user time was not honoured.**
A compositor can grant a token and still refuse focus, for example when the user touched another window in between.
Fix: after an automatic upgrade, the new image checks for a focus event within about 1 s. If none arrives, it records
"focus hand-over unreliable on this display", and from then on the policy defers while the window is focused. This
keeps the decision with code (USER-13).

**N-R11. Judge rescue peers at accept time.**
The SEC-H17 checks (`SO_PEERCRED`, `/proc/<peer>/stat`, `environ`) and the adopt pid check need no data from the peer.
Run them at accept and close a failing peer at once, so there is no pending unauthenticated state for an in-scope child
to fill up to the cap. Only the nonce of an adopt session needs a read. Bound that read with a short timeout.

Verdict: APPROVED
