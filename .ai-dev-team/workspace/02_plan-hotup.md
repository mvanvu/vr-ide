# Hot upgrade: install a new build and switch to it in place, same pid, nothing restarts (plan rev 3, threat model 02_threat-model-hotup.md rev 3)

User request (vi): "Phải làm sao cài lại mà không phải reload ide". After `scripts/install.sh` puts a new build at
`~/.cargo/bin/vr-ide`, every running vr-ide notices it and, when code decides it is safe (USER-13), re-executes the new
binary **in the same process** (execve, same pid). Windows, tabs, editors with unsaved text, terminals (shells and their
children, scrollback), AI sessions (claude/codex PTYs), the team runtime (MCP socket, tokens, workers, heavy runs) and
remote windows keep going. No quit, no reopen, no "save session and restart".

`src/` below = `crates/vr-ide/src/`.

Rev 2 changes (review_plan-hotup.md B1–B10, N1–N16; decisions D115): commit point = ACK1 before any thread starts, the
fallback applies only before it (B1); RELEASE from every exit path, no second upgrade before ACK2 (B2); the "keeper" is
renamed **handoff holder** (N16) and hardened (setsid, signals, name, fds before blob, outcome when it dies) (B3); rescue
bound to the original tty, foreground group, ancestry and env, nonce out of the socket name (B4); every module contract
gets `resume` and freeze holds no lock guard across loop ticks (B5); new row HU-20 for app/workspace/editor-view state
and the App-from-handoff constructor (B6); orphan reaper over a per-pid list taken at start (B7); one in-flight
registry covering MCP call threads (overdue included) and every vr-git-write call (B8); code rules instead of user
choices (B9); rows HU-4b, HU-9, HU-13, HU-14b and spike HU-S2 split (B10, N13).

Rev 3 changes (review "Re-check (rev 2)" B-R1, B-R2, N-R1..N-R8; decisions D115-19..): automatic tier-B restart only
when each terminal's session holds the shell alone, v0 restart palette-only (B-R1); an automatic upgrade never recreates
a focused window without an xdg-activation token (B-R2); HU-4a encodes the grids by a swap order that keeps the alt
screen and `resume` rebuilds the Term from `EmuState` (N-R1, Term is not Clone); rescue resets signals, skips dropped
fds, applies its own arguments after rescue (N-R2, N-R5, N-R8); only accepted rescue sessions count, ancestor rule
narrowed (N-R3, N-R4); --tui SIGTERM/SIGHUP flag handler and holder tty-hangup release (N-R6); ACK2 by wall-clock timer
(N-R7). Spike rows unchanged.

## Spec

### Why execve in place works
- **Same pid**: every child (shells, claude, worker shims, heavy shims, ssh) stays *our* child, so it can still be waited
  for (`waitid`) and signalled by group; the shims' parent check (`getppid() == parent`, parent pidfd) stays true and they
  do not kill their groups (orch/shim.rs). The MCP socket is `<run>/<pid>.sock` (mcp.rs `socket_path`) and the ssh control
  folder is `<state>/cm/<pid>-<hex>/` (vr-remote ssh/control.rs): both names stay right.
- **Open files survive exec unless CLOEXEC**: everything vr-ide opens is CLOEXEC (Rust default, rustix flags). A `flock`
  belongs to the open file description, so a lock fd that reaches the new image keeps the lock without any gap.
- **Drop never runs**: execve replaces the image; no `Drop` (Terminal kills its group, McpServer unlinks the socket,
  Runtime kills workers, Remote sends `-O exit`) runs. The old process must only quiesce, never tear down.
- **No disk copy of the old binary is needed**: cargo install replaces the file by rename (spike HU-S1 confirms); the old
  inode lives on while mapped. Before exec the old image opens `/proc/self/exe` (an fd on the old inode) and hands it
  over; the new image can fall back with `execveat(fd, "", AT_EMPTY_PATH)` (or `/proc/self/fd/N`) until its commit point.
- **Exec only from the thread-group leader** (N10): `exec.rs` and `fallback.rs` assert `gettid() == getpid()`. A panic on
  another thread never execs; it asks the main thread (the panic hook is already main-only, recovery.rs
  `install_hook_for`).

### Not inheritance: fds go through a handoff holder process
Clearing CLOEXEC on the kept fds before execve would leak them to any child another thread forks in that window (git,
index, ssh). Instead no fd in the old image is ever made inheritable:
1. The old image spawns a **holder** `vr-ide handoff-hold` (its own image, `/proc/self/exe`) with one end of a socketpair
   dup2'ed to fd 3 in `pre_exec`, fds 0-2 on `/dev/null`, `close_range(4, ~0)`, `setsid()` (own session, no controlling
   tty, so closing the terminal does not SIGHUP it), argv[0] and comm `vrh-hold` (a broad `pkill vr-ide` / `pkill -f
   vr-ide` does not match it). The holder ignores HUP, INT, QUIT and PIPE for its whole life and TERM until ACK1; it
   sets `PR_SET_DUMPABLE 0` and `RLIMIT_CORE 0` (N7).
2. The old image sends **every kept fd first** (`SCM_RIGHTS`, batches ≤ 253), then the secrets section, then the blob
   (total blob cap 128 MiB, refused above it, R4), so an allocation failure on the blob never costs the fds. The
   controlling tty (--tui) is sent as one more fd, kind `tty`, with its `st_rdev` recorded.
3. It execs the new binary with `VR_IDE_HANDOFF=<socket>:<nonce>:<holder pid>` passed in an **explicit envp** to
   `execveat` (never `set_var`, N9) and argv `[argv0, "--handoff", "--frontend=window|tui", ("--detached")]` (N2: the
   frontend kind and detached flag survive even if the holder is lost). The holder listens on `<run>/handoff-<pid>.sock`
   (0700 run dir, 0600 socket, SEC-O4 rules; the nonce is **not** in the name, B4). The new image removes the variable
   first thing in `main`, connects, proves itself (SO_PEERCRED pid == the old pid, uid, nonce) and receives everything
   with `MSG_CMSG_CLOEXEC`.
4. The holder is also the **failure net**: it holds duplicates of the PTY masters, sockets and locks until the new image
   commits (ACK1) and then until it is healthy (ACK2 = 30 s of event-loop ticks) or ends normally (RELEASE). States:
   `WAIT_ADOPT → SETTLE → done`, and `RESCUE` when the old pid dies without RELEASE before ACK2.
5. **Drop requests** (N11): every adopted fd is wrapped in `AdoptedFd`; when the new image closes one before ACK2 (worker
   stdin close, an AI tab closed, the team stopped, a lock released) the wrapper asks the holder to drop its duplicate,
   so no release waits for ACK2.

### Flow
Old image (main thread, event loop):
1. Trigger: code decides (see "Code rules", USER-13) or the user presses `ctrl+f10` / palette "vr-ide: Upgrade Now".
2. **Pin** the new binary: open it (`O_RDONLY|O_NOFOLLOW|O_CLOEXEC`), trust checks (SEC-H6), keep `(dev, ino, size, mtime)`.
3. **Quiesce** (UI stays live, status line "Upgrading… waiting for <reason>"), overall limit **10 s** (N14): on timeout
   everything resumes and code retries at the next idle moment. Quiesce passes when:
   - the session writer is flushed and no local or remote save is pending;
   - MCP connection threads are parked before their next frame read, so no new call starts; `wait_agents` returns early
     as a normal "nothing new"; a pending `ask_user` is carried, not waited;
   - the **in-flight registry** (`handoff::inflight`, B8) is empty. Every MCP call thread holds a guard for its whole
     life, overdue ones past `CALL_LIMIT` included, and every vr-git-write call in `orch/{lifecycle,tools,merge}.rs`
     holds one around the child. A merge job, a team account switch, a USER-7 automatic switch, a remote
     connect/reconnect, a project replace and a previous upgrade still settling (before ACK2, B2) also hold guards. Each
     guard names its **defer reason**. `inflight::try_close()` succeeds only at zero; after it, `enter()` blocks until
     resume. Every call site calls `enter()` before any side effect, so a thread blocked there that ends at exec has
     done nothing.
   - UI git writes: none exist today (vr-git-write is used only by orch). Read-only git, index and search children are
     waited for (≤ 2 s) or left to the orphan reaper.
   - No merge job is cancelled; a merge simply defers the upgrade until it ends (B9).
4. **Freeze**: terminal readers stop after the bytes they already read are parsed (no read is lost; unread bytes stay in
   the kernel PTY buffer for the new reader); waiters stop reaping (a child that exits now stays a zombie for the new
   image); worker stdout/stderr readers stop and hand over their partial line; heavy monitors stop; --tui input is frozen
   only after a poll shows no pending event (N15). Freeze uses **flags plus a wake, never a `MutexGuard` held across
   event-loop iterations** (B5). Every module returns its section + the fds it keeps (as indexes into one fd list, never
   raw numbers).
5. **Durable copy**: modified buffers (local, and remote ones under the existing remote recovery place key, N8) + UI
   state (no secrets, no terminal grids) to `<state>/handoff/<pid>-<nonce>.json` (0600, O_EXCL|O_NOFOLLOW in a 0700
   folder, fsync), so unsaved text survives even if everything else fails.
6. **Probe**: run the pinned binary as `handoff-probe` (exec'd via `/proc/self/fd/3` after a `pre_exec` dup2, so the
   probed inode is the pinned one), blob on stdin (secrets stripped), minimal env, no other fds, 3 s limit. It must parse
   the blob fully (dry-run adopt without fds) and print `{ok, formats, sections, build_id, version}`. Any refusal → 9a.
7. **Holder**: spawn, send fds, secrets, blob; wait for "ready"; poll its socket for HUP right before exec.
8. **Exec** the pinned fd (`execveat AT_EMPTY_PATH`, fallback `/proc/self/fd/N`) with the explicit envp and argv above.
9a. Any failure before exec returns (pin, quiesce timeout, probe, holder spawn or death, execve error): every module's
    **`resume`** runs (readers resume, waiters reap again, connections unparked, registry reopened), the holder is told
    to exit, the durable copy is removed — the running build continues exactly as before, with one notice saying why.
    A quit requested during quiesce cancels the upgrade (resume, then quit).

New image (`main`, the `--handoff` branch runs **before** `take_child_flag`, `choose_ui`, `detach::wanted`, session lock,
config or terminal setup, N2; the frontend kind and detached flag come from argv, the resolved login PATH from the blob):
10. **Orphan list first** (B7): before any thread or child, list `/proc/*/stat` with `ppid == getpid()` and record
    `(pid, start time, is-shim)`.
11. **Validate (phase V)**: take and remove `VR_IDE_HANDOFF`; connect to the holder; receive fds, secrets, blob;
    validate every fd against its declared kind (SEC-H4, PTY master by `TIOCGPTN` == the recorded pts number, N6) and
    every pid (child of this process + recorded start time, SEC-H5); build every structure (App from handoff, HU-20;
    documents; terminals; AI panel; runtime; remote) **without starting a thread, reading an adopted fd, reaping a child
    or drawing a frame**. Subtract adopted pids and the holder from the orphan list.
12. **Fallback before the commit point only** (B1): an `Err` or a panic in phase V re-execs the old binary (old-exe fd,
    explicit envp with the same `VR_IDE_HANDOFF` plus `VR_IDE_HANDOFF_FALLBACK=1`). Nothing live has been touched, so the
    holder's blob is still exact. The fallback image adopts in **per-entry mode**: an entry that fails validation is
    skipped and named in one notice (its holder duplicate closes at ACK2), never a whole refusal. Only a blob the
    fallback image cannot parse at all (its own format, so only a damaged copy) makes it start normally in the same pid
    from session.toml + the durable copy as recovery, with a loss notice. The failed build is marked (not offered again
    until another file appears).
13. **Commit point = ACK1**: the new image sends ACK1, then starts every thread (terminal readers/writers/waiters,
    MCP accept and connection threads, worker readers, heavy monitors, remote session), `SIGWINCH` to each adopted
    foreground group, first frame. From ACK1 on the holder's blob is stale and is never adopted again: an `Err` while
    starting one module is reported for that entry only; a panic is an ordinary crash (the panic hook writes recovery from
    live buffers, process ends without RELEASE → holder RESCUE with fds only).
14. **Settle (ACK1 → ACK2)**: the durable copy is refreshed from live buffers after every 2 s of edit idle (write new +
    rename in the same folder, same rules), so a hard crash in the window loses at most the last 2 s of typing. ACK2 =
    30 s of wall time measured by a timer wake on the main loop, plus at least one completed frame (rev 3, N-R7; an idle
    window does not tick): the holder exits, the durable copy and the old-exe fd go.
15. **RELEASE** (B2): `event_loop::exit`, `exit_with`, the SIGTERM path, a normal return from `main` and the v0 restart
    send RELEASE to a live holder before the process ends or execs; the holder then closes everything and exits with no
    rescue. The fallback and rescue images do the same. --tui gets a SIGTERM/SIGHUP flag handler (no SIG_IGN) that ends
    through the same exit path, so RELEASE is sent there too (rev 3, N-R6). As a second net the holder polls the recorded
    tty fd: `POLLHUP` (terminal closed, logout) followed by the old pid's death means release, not rescue.
16. **Orphan reaper** (B7): reaps only the recorded orphan pids, one `waitpid(pid)` each (start time re-checked); never
    `waitpid(-1)`/`P_ALL`, so children the new image spawns keep their own status.

### Holder lost (B3)
- Holder dies after the fds were sent but before exec: the old image still has its own copies → 9a (resume, notice).
- Holder dies after exec, before the new image received the fds (ECONNREFUSED, EOF or a short receive): the running
  state is gone (the kernel closed the last PTY masters, locks freed). The new image does a **normal start in the same
  pid** with the frontend from argv: session restore from session.toml (flushed at quiesce), the durable copy reopened as
  modified recovery tabs, and SIGTERM to the process group of every orphan marked `is-shim` (no worker runs untracked);
  the team runtime starts with its normal crash reconcile, so rows resume by session id. One notice: "Upgrade lost the
  running state: N terminals and M AI sessions ended; unsaved text restored; team rows resume".
- Holder dies after ACK1: the new image already owns everything; notice "upgrade safety net ended early"; the durable
  copy is removed at what would have been ACK2.

### Rescue (the new image dies before ACK2 without RELEASE: SIGSEGV, abort, OOM, panic after ACK1, SIGKILL)
The holder sees the old pid's pidfd fire without RELEASE. Shells, claude PTYs, login tabs and ssh masters survive because
the holder still holds their masters (no hang-up). Workers and heavy runs die (their shims kill their groups when the
parent dies, SEC-O8 kept on purpose); their rows are resumable by session id as after any crash. A rescue after ACK1
restores the frozen grids and prints one marker line in each terminal ("[vr-ide: output between <time> and now is not
shown]") before the repaint.
- Window mode: the holder execs the old binary in `--handoff-rescue` mode (single-threaded, no children, so its fds can
  be made inheritable safely), which adopts as a **non-parent** (waiters through pidfd, exit code reported as "ended"),
  per-entry mode, the team runtime with its normal crash reconcile and a fresh MCP socket for its own pid. Before the
  exec the holder restores SIG_DFL for every signal it ignored and clears its signal mask, and the `--handoff-rescue`
  branch checks it again first thing (rev 3, N-R2: SIG_IGN survives execve and would reach every later shell).
- Dropped fds (rev 3, N-R5): the holder marks every fd index it dropped on request after ACK1 (tab closed, worker stdin,
  team stopped); the rescue image skips the entries whose fds were dropped instead of failing SEC-H4 on them.
- --tui: the shell takes the terminal back. The holder writes one line to the recorded tty ("vr-ide stopped — run
  vr-ide again in this terminal within 10 minutes to get your terminals back") and waits. **The next plain `vr-ide` (or
  `vr-ide --tui`) started on that tty finds the live holder by itself** and rescues (B9); `vr-ide --rescue` is only an
  alias. A rescue client is served only under the SEC-H17 checks (B4): its controlling tty (`/proc/<pid>/stat` `tty_nr`)
  is the recorded tty, it is in that tty's foreground group (`tpgid == pgrp`), no ancestor is a vr-ide-started agent or
  worker (rev 3, N-R4: a `vr-ide --tui` run inside a terminal tab of a vr-ide window is legitimate), and its
  environment carries no `VR_IDE_*` variable vr-ide sets for agents and workers. Only an accepted session counts; a
  refused peer is closed at once and pending connections are capped (rev 3, N-R3). One accepted rescue session, then the
  socket is unlinked. After 10 minutes the holder exits (buffers are in the durable copy and reopen as recovery at the
  next start).
- Arguments of the rescuing start (rev 3, N-R8): rescue first, then the start's own arguments are applied as an `open`
  (a folder or file is opened in the rescued IDE; `--session` names are ignored with a notice). A plain start on
  **another** tty that finds a live holder does not rescue; it says "terminals of the stopped vr-ide are kept for rescue
  in <tty> until <time>" and starts normally (as viewer if the lock is held).

### Format and compatibility
- `HandoffState { major, minor, writer_build, writer_version, pid, nonce, created, sections: [Section] }`; each section
  `{ kind, required, body }`. Fields are additive within a major (serde defaults, unknown fields ignored); a reader keeps
  readers for every major back to 1. A section kind the reader does not know is dropped only when `required = false`
  (sections that carry fds or pids are always required).
- The probe reports the majors and section kinds it reads; the old image execs only when every section it wrote is
  covered. Otherwise no exec, and the v0 rule below applies.
- **v0 restart** ("vr-ide: Restart With Session Restore"): execs with the frozen **v0** format: session.toml as today + a
  list of recovered buffers that reopen as modified tabs. v0 is never changed; every build reads it. **v0 is
  palette-only** (rev 3, B-R1, D115-19): it loses shell environment, history and scrollback, which code cannot judge
  (USER-13 leaves that to the user). Code never runs it by itself; the notice "build X cannot take over running state
  (format N)" lists what would restart (N terminals, M AI sessions reopen by conversation id, workers paused) and names
  the palette command.
- A downgrade (newer format → older binary) is refused by the probe the same way.

### Detection
- At start, record the launch path (`/proc/self/exe` resolved before any replace, " (deleted)" never kept) and the
  running inode. Watch its folder (inotify `IN_MOVED_TO | IN_CLOSE_WRITE` on that name; 5 s `stat` poll fallback).
- **Ready rule** (N3): a candidate is ready when `share/vr-ide/install-done` (written last by install.sh, holding the
  build id) names its build, or, for a plain `cargo install`, after 10 s with no write under `bin/` and `share/vr-ide/`.
- Candidate = regular file, owned by euid, not group/other-writable, different `(dev, ino)` or `(size, mtime)`, not in
  the failed-builds list; then a quick `handoff-probe --version` (no blob) for build id/version. Versions are compared
  (N5): an older version is never taken automatically; the notice says "older build".
- Same build re-exec ("Upgrade Now" with no new file) is allowed (useful for testing the path); it is a palette action,
  so no confirm is needed.

### Code rules (USER-13, B9)
- `upgrade.auto = "auto" | "notify" | "off"`, **default `auto`**. In `auto` code upgrades by itself when: the probe
  passes, the build is not older, the registry has no defer reason, no input for 5 s, no IME composition, no login or
  password prompt shown in a login tab, no tier-B restart would be needed unless allowed (below), and the window rule
  below holds. Afterwards one notice: "Upgraded to
  vr-ide <version> (<build>) — terminals and AI sessions kept". `notify` shows "vr-ide <version> (<build>) installed —
  ctrl+f10 switches now"; `off` shows nothing. `--tui` reaches the command through f1 too (USER-5).
- A blocked upgrade waits and names its defer reason in the status line; it starts by itself when the reason clears. No
  "Upgrade anyway" button, no merge cancel.
- **Window rule** (rev 3, B-R2, D115-20): an automatic upgrade never recreates a focused window without a focus
  hand-over. On X11 the new window takes focus from the carried state. On Wayland the old image calls winit 0.30
  `WindowExtStartupNotify::request_activation_token` during quiesce; the token travels in the blob and the new window is
  created with `WindowAttributesExtStartupNotify::with_activation_token`. When no token arrives within the quiesce limit
  (or the compositor has no xdg-activation), a Wayland window is upgraded automatically only while it is unfocused or
  minimized; otherwise the upgrade defers with the reason "window focused". `ctrl+f10` (user input) is not held back.
- **Session-only rule** (rev 3, B-R1, D115-19): a restart of any terminal (tier B) is automatic only when the PTY's
  session holds the shell alone: no other process in the session, no background job. Locally read from `/proc/*/stat`
  (`session` field == shell pid, only the shell matches). For a remote terminal it needs a remote-side query; vr-remote
  has none today (its `Foreground` gives only the foreground group), so tier B is never automatic unless HU-12a adds
  that query (HU-S4 decides).
- v0 is palette-only; --tui rescue as above; no prompt anywhere in the flow.

### Remote windows
- The ssh master runs in the out-of-view login tab (a local PTY): adopted like any terminal; the control folder path is
  carried, never recreated or removed.
- Tier A (when spike HU-S4 shows the vr-remote session can be frozen and the negotiated protocol version is one the new
  binary speaks): the helper's ssh channel process (pid + stdin/stdout/stderr pipes) and the quiesced session state
  (stream table, credit, watches, next ids) are adopted; remote terminals and remote AI sessions keep running.
- Tier B (protocol not shared, or tier A not built yet): code upgrades the window by itself only under the session-only
  rule (every remote terminal's session holds its shell alone, by a remote-side query) and with every remote AI session
  quiet ≥ 10 s. Without that query (today) tier B is never automatic: the upgrade defers with the reason "remote
  terminals would restart (N)" and runs on `ctrl+f10` / the palette, which the user presses knowing that. Either way the
  window then reconnects through the kept master (no password prompt), fence checks as R21, remote PTYs restart in their
  folders, and the notice says "remote terminals restarted (N)". No confirm dialog.
- Unsaved remote buffers go into the durable copy under the existing remote recovery place key (`recovery::place_prefix`)
  and reopen only in a window connected to that place, never as a local path (N8, SEC-H16).

## Acceptance criteria
- AC-H1 detection: within 5 s after install.sh writes its done marker (or 10 s quiet after a plain cargo install), every
  running vr-ide (window and --tui) acts per `upgrade.auto`; none for the same inode/build, a partial file, a file not
  owned by the user, or a build that failed before; an older build is never taken automatically.
- AC-H2 trigger and code rules: default `auto` upgrades by itself under the rules above and shows one notice after;
  each blocking condition (defer reason, input in the last 5 s, IME, login prompt, a tier-B restart not allowed by the
  session-only rule, a focused Wayland window without an activation token, older build) holds it back and the status
  line names it; a terminal session with a background job (`sleep 1000 &`) or any other process besides the shell
  blocks every automatic restart of that terminal; `notify`/`off` behave as specified; `ctrl+f10` and the palette command
  upgrade; one key per command (USER-5), keymap table and docs updated.
- AC-H3 in place: after the upgrade the pid is unchanged and `/proc/<pid>/exe` is the new inode; no dialog; first frame
  of the new image ≤ 2 s after the trigger with 20 terminals of 10 000 lines (measured, reported).
- AC-H4 editors: every tab returns with path, text byte-identical (unsaved included), modified flag, encoding, line
  ending, cursor and selections, scroll, read/edit mode, active tab, explorer state, find/replace and workspace search
  queries; undo/redo history of every buffer works across the switch; an external change after the switch is still
  detected (disk snapshot carried). Transient popups (palette, menus, pickers) close. (No commit message box exists in
  vr-ide today, so no draft is carried.)
- AC-H5 terminals: every local terminal keeps its shell pid and children (`sleep 1000`, a full-screen `vim`/`htop`
  continue); history and screen are identical cell by cell (text, colours, flags, wide chars), cursor, modes (alt screen,
  bracketed paste, mouse, app cursor/keypad, keyboard flags), title and folder; `seq 1 300000` running across the switch
  is checked through a debug-only byte tap on the emulator input (checksum equals that of `seq 1 300000`, N12); queued
  input is delivered; an exit after the switch shows its exit code; a child that exits during the switch is reported
  with its code.
- AC-H6 AI sessions: every claude/codex tab keeps its pid and conversation, needs no input, keeps its account hold (an
  account removal tried during the switch is refused), its change records and banner, usage display and limit state;
  the USER-7 automatic account switch still works after an upgrade — proven on a real build with the real limit text
  (USER-7); a switch in progress defers the upgrade.
- AC-H7 team: the orchestrator lock is never free (a second vr-ide viewer polling `try_acquire` never takes over); the
  socket path is unchanged and not re-bound; leader and worker bridges keep their connections and tokens (no dead-token
  notice, no re-auth); a tool call sent during the drain is answered after the switch; an overdue call (past
  `CALL_LIMIT`) and a vr-git-write call in flight defer the upgrade; a pending `ask_user` survives and its answer reaches
  only the asking leader; running workers keep their pids, their stream lines continue with no line lost or duplicated,
  `report_done` after the switch works; heavy runs keep their slot and pid, `heavy_status` reports them and their exit
  reaches the caller; no row becomes paused or stalled because of the switch; an active merge job defers the upgrade
  (status line names the task) and the upgrade runs by itself when it ends.
- AC-H8 remote: a remote window keeps its master and (tier A) its helper connection and remote PTYs; tier B upgrades by
  itself only under the session-only rule through a remote-side query (without that query it never upgrades by itself
  and defers with "remote terminals would restart (N)" until `ctrl+f10`/palette), with no password prompt and the count
  in the notice; unsaved remote buffers survive under their place key and never become local paths.
- AC-H9 frontends: on X11 window mode recreates the window at the same size/position/maximized state within 1 s of the
  old one closing, focus kept, and text copied before the switch still pastes; on Wayland size and maximized state are
  kept, position is what the compositor gives, and focus is kept when an xdg-activation token was granted; without a
  token a focused Wayland window is never recreated automatically (B-R2); --tui shows no shell screen
  in between, keeps raw mode/alt screen/mouse/keyboard flags without stacking them, and the terminal is restored to the
  termios captured before raw mode when the upgraded vr-ide quits (N1). Window mode is checked on a real build (REAL,
  HU-18).
- AC-H10 locks: session.lock, orchestrator.lock, account holds, changes locks and heavy slot locks are held without a gap
  (a helper process trying each flock in a loop across the switch never gets one); a lock the new image releases before
  ACK2 is free at once (drop request, N11).
- AC-H11 compatibility: unknown major/section, probe crash, timeout or non-zero exit → no exec, the running build
  continues untouched, one notice naming the palette command; the v0 restart reopens recovered buffers as modified tabs
  and never runs by itself (palette only, B-R1).
- AC-H12 failure (fault injection at every stage, expected outcome each):
  - pin, quiesce timeout, probe, holder spawn, holder death before exec, execve error → every module resumes in place,
    one notice, retried at the next idle moment;
  - `Err` or panic in phase V → fallback to the old binary in the same pid, everything adopted (per-entry skips named),
    build marked failed, one notice;
  - holder killed after exec before the receive → normal start in the same pid, buffers from the durable copy, shim
    groups ended, rows resumable, honest loss notice;
  - panic after ACK1, SIGSEGV/abort/SIGKILL before ACK2 → holder RESCUE: terminals and AI PTYs reattached (window: by
    itself; --tui: by the next plain vr-ide on that tty), workers resumable;
  - normal quit, `exit_with` and SIGTERM before ACK2 → RELEASE, no rescue, no lock left held;
  - in every case no unsaved text older than 2 s is lost.
- AC-H13 repeated: three upgrades in a row (A→B→C→C') work, each after the previous ACK2 (an earlier trigger defers with
  "previous upgrade settling"); open fd count and thread count after them equal the counts before (no leak); the old
  inode is released after ACK2.
- AC-H14 security: every SEC-H item has its proof test.

## Architecture
New module `src/handoff/` (HU-1 writes every `pub mod` line and stub up front, plus the cli/main dispatch lines and the
`app_handoff` mod line):
- `format.rs` — HandoffState, sections, versions, caps, v0, durable copy write/read/refresh/sweep.
- `inflight.rs` — the in-flight registry (guards with a defer reason, `busy()`, `try_close()`, `reopen()`); real code
  in HU-1 so every row can use it.
- `fds.rs` — fd list, `AdoptedFd`, SCM_RIGHTS send/recv in batches, MSG_CMSG_CLOEXEC, per-kind fd validation (TIOCGPTN).
- `holder.rs` — `vr-ide handoff-hold` (WAIT_ADOPT → SETTLE → done, or RESCUE), hardening, its socket, adopt-peer and
  rescue-peer checks, RELEASE, drop requests.
- `detect.rs` — launch path, watch, ready rule, candidate checks, version compare, failed-builds list.
- `probe.rs` — `vr-ide handoff-probe` (version mode and parse-only mode) and the caller side.
- `policy.rs` — pure decision function (USER-13): upgrade now / wait(reason) / notify / v0 restart / nothing.
- `quiesce.rs` — barrier over the registry with the 10 s limit, freeze/resume driver over the modules.
- `exec.rs` — pin, durable copy, probe, holder, execveat with explicit envp (old side).
- `adopt.rs` — new-side phase V, commit (ACK1), start, settle refresh, ACK2, RELEASE.
- `reaper.rs` — orphan list at start and per-pid reaper; floor path for a lost holder.
- `fallback.rs` — phase-V fallback exec of the old binary, per-entry mode, failed-build marking.
- `rescue.rs` — non-parent adoption (`--handoff-rescue`, plain-start rescue on the same tty, `--rescue` alias).

Module contracts (each module owns its `freeze` / `resume` / `adopt` triple; the driver only collects; `resume` brings
the frozen object back to exactly its pre-freeze behaviour; `adopt` builds without starting threads and returns a
`start()` the driver calls after ACK1, B1/B5):
- vr-term: `Terminal::freeze(&self) -> FrozenTerm { master: OwnedFd, pts, pid, start, size, cell_px, emu: EmuState,
  pending_input, title, alt_left, marker_seen }`, `Terminal::resume(&self)`, `Terminal::adopt(FrozenTerm, extras,
  notify, Parent::Yes|No) -> Pending<Terminal>`. A raw-fd master backend replaces portable-pty's `Box<dyn MasterPty>`
  for adopted terminals (no from-raw-fd constructor exists). `EmuState` is a compact encoding (per line: UTF-8 text +
  attribute runs + wide/zero-width extras; cursor, saved cursor, modes as DECSET replays, scroll region, tab stops).
  Rev 3 (N-R1): alacritty_terminal 0.26 `Term` is not `Clone` and `inactive_grid` is private; `swap_alt()` is the only
  way to the other grid and entering the alt screen resets the alt grid and overwrites the primary's saved cursor. So:
  outside the alt screen only the active grid is encoded (the alt grid carries nothing); inside it, the alt grid is
  encoded first, then `swap_alt()` (leaving the alt screen, which keeps the primary), then the primary is encoded. The
  live Term is thereby changed, so **`resume` replaces it with a Term decoded from `EmuState`** (the decoder runs on
  every rollback too). Decoding into a fresh Term writes the primary first, enters the alt screen, then writes the alt
  grid and restores both saved cursors. This order needs HU-S3 evidence; if the spike shows a gap (e.g. saved cursor not
  restorable through the public API), the fallback design is a byte replay (encode the grids as escape sequences fed
  through the parser) and HU-4a states which one it built. Attached (remote) terminals freeze only the emulator.
- vr-core: `Document::freeze/thaw` (text only when modified; path, encoding, line ending, read_only, saved revision,
  disk snapshot, backing, history); freeze is a pure read, so resume is a no-op.
- app (HU-20): `app_handoff::freeze(&App) -> AppSection` (editor views: cursor, selections, scroll, read/edit mode; tab
  order and active tab per pane; explorer expanded/selected; find bar, search panel and replace queries; layout) and
  `App::from_handoff(..)`, which replaces `App::load_workspace`'s fresh loads and then starts only what is not adopted
  (`start_watcher`, `watch_root`, `start_index`, `start_git`, `remember_workspace`) after ACK1.
- session.rs: `session::Keeper::freeze -> (lock fd, saved state)`, `resume`, `adopt` (the name `Keeper` stays for the
  session object; the process is the "holder"); recovery.rs: durable buffer copy entries and the panic-hook hook point.
- orch: `McpServer::park/freeze/resume/adopt`, `Worker::freeze/resume/adopt`, `Watchdog::adopt(pid, start, opts)`
  (waitid-based, no `Child`), `Heavy` run freeze/resume/adopt, `Orchestrator::freeze/resume/adopt` (no reconcile for
  adopted rows), tools: pending ask carried, `wait_agents` early return, registry guards around vr-git-write calls and
  merge jobs.
- ai/handoff.rs: AiPanel sessions; commands/terminal.rs: TermTab (login hold, ssh session, connect login).
- remote: tier A (`vr_remote::Session::freeze/resume/adopt`, transport pipes, ssh channel pid) / tier B.
- frontends: window geometry + clipboard text; TUI "already entered" (termios captured before raw mode, keyboard flags
  popped before exec and pushed once after).

## Order
Wave 1: spikes HU-S1, HU-S2a, HU-S2b, HU-S3, HU-S4, HU-S5 ∥ HU-1.
After HU-1 (and each row's spike): HU-2, HU-3, HU-4a, HU-5, HU-6, HU-7, HU-8a, HU-12a, HU-13b in parallel
(disjoint files). HU-19 after HU-3; HU-20 after HU-5. Then HU-4b1 → HU-4b2 → HU-11 → HU-10; HU-8a → HU-8b → HU-9a → HU-9b; HU-12a →
HU-12b; HU-13a. Then HU-14a → HU-14b → HU-14c → HU-15. HU-16 after HU-3 and HU-14a. HU-17 (e2e) and HU-18 (docs + real
QC) last.
Critical path: HU-S3 ∥ HU-1 → HU-4a → HU-4b1 → HU-4b2 → HU-11 → HU-10 → HU-14a → HU-14b → HU-14c → HU-15 → HU-17 →
HU-18.
First to start: HU-1 and all six spikes now; HU-2 as soon as HU-1 and HU-S2a are in.

## Risks
- R1 PDEATHSIG fires when the *thread* that forked exits (watchdog.rs doc); execve ends every non-main thread. Shimmed
  children clear it (shim.rs) so workers/heavy survive; direct children with PDEATHSIG (vr-git-write runs) die → every
  vr-git-write call holds a registry guard, so the quiesce waits for them (B8). Spike HU-S2b proves both and that a
  parent pidfd does not fire on exec.
- R2 A reaped-but-unrecorded exit during freeze loses the exit code → waiters stop reaping at freeze (flag; `wait_loop`
  already waits with `NOWAIT`, so the zombie stays for the new image).
- R3 Partial reads lost at exec → readers pause only at a chunk boundary after parsing; partial lines carried.
- R4 Blob size (20 × 10 000-line terminals): compact line encoding, no per-cell JSON; size measured in HU-4a; 128 MiB
  total cap with a clear refusal (keep running) above it; fds are sent before the blob.
- R5 Protocol drift: a bridge or statusline helper started from the new file talks to the old server before the
  upgrade (already true today) → the bridge auth line and relay stay frozen (test in HU-7).
- R6 `current_exe()` returns "<path> (deleted)" after install in the old image → HU-19 uses the launch path captured at
  start everywhere (N4 list) and a grep test keeps it that way.
- R7 Remote tier A depends on vr-remote session internals (HU-S4); tier B is the floor.
- R8 X11: the old window disappears at exec (connection closed) → visible blink; clipboard ownership lost → re-owned by
  the new image from the carried text. Wayland: position/focus not settable (AC-H9).
- R9 The holder's duplicates delay releases → drop requests for every adopted fd closed before ACK2 (N11).
- R10 Kernel/libc behaviour differs on other distros (no `close_range`, no pidfd): fall back to iterating
  `/proc/self/fd` and to `/proc/<pid>/stat` polling; refuse the upgrade (notice) when neither works.
- R11 USER-7: account-switch state in flight cannot be frozen safely → registry guard (defer reason); real-build proof
  in HU-18.
- R12 Stale state after the commit point (B1) → no fallback after ACK1; rescue shows a missing-output marker; durable
  copy refreshed during settle.
- R13 A user `kill -9` before ACK2 looks like a crash → window-mode rescue reopens a window (accepted, D115).

## Spikes (notes only, no repo change; scratch in the session scratchpad)
- HU-S1 cargo install replace semantics (rename vs rewrite, staging dir, ETXTBSY), inotify events seen, `/proc/self/exe`
  stat identity after replace, current_exe text after replace, the order install.sh writes binary and helpers in (N3).
- HU-S2a exec mechanics on kernel 6.8: execveat AT_EMPTY_PATH / `/proc/self/fd/N` on a CLOEXEC fd from winit's
  main-thread handler and from the TUI loop; explicit envp; std `Command::exec` signal-mask/SIGPIPE reset; `close_range`
  via rustix; a `pre_exec` doing dup2 + setsid + signal ignores + PR_SET_NAME; SCM_RIGHTS of 300 fds with
  MSG_CMSG_CLOEXEC.
- HU-S2b children across exec: PDEATHSIG of children forked by non-main threads (shimmed survive, unshimmed die); parent
  pidfd and `getppid` seen by a shim across the exec; zombie retention (SIGCHLD disposition not SIG_IGN anywhere);
  `waitid` on a pid after exec; `/proc/<pid>/stat` `tty_nr`/`tpgid`/`pgrp` for a process on a tty and one off it (B4).
- HU-S3 alacritty_terminal 0.26: read both grids (1049l trick on a copy of the Term), write cells back through
  `grid_mut`, cursor/saved cursor/modes/scroll region; encoded size for 10 000 lines; raw master from a dup'ed
  portable-pty fd (read/write/resize/`tcgetpgrp`/`TIOCGPTN` via rustix); waitid on a pid after exec.
  Rev 3 note for the running HU-S3 (leader forwards; the spike row is unchanged): "a copy of the Term" is not possible
  (Term is not Clone); test instead the swap order in the Architecture (alt grid, `swap_alt`, primary) and the decode
  into a fresh Term including both saved cursors, and report whether a byte replay is needed. Same for the running
  HU-S4: report whether the helper can answer "which processes are in this PTY's session" (needed for automatic tier B).
- HU-S4 vr-remote: can a quiesced `Session` (streams, credit, heartbeat, request ids, watches) be frozen, resumed and
  rebuilt over the same transport? Decides tier A scope (HU-12a) or tier B only.
- HU-S5 --tui across exec (crossterm alt screen, raw mode and its private saved termios, kitty keyboard push/pop, mouse,
  bracketed paste, pending input in crossterm's buffer) and winit window position/size/maximized restore on X11 and
  Wayland + X11 clipboard re-own.

## Task board
Guard for every Rust row: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (heavy, via
run-heavy.sh). Tests live inside each module; every verify note states the test count it ran, and 0 tests run fails.
Every freeze row also tests `freeze → resume → same behaviour as before` (B5). USER-11 holds for every brief written while
the user is away.

| ID | Task | Owner | Depends on | Tags | Rules | Files | Verify with | Size | Model | Status | Rounds |
|---|---|---|---|---|---|---|---|---|---|---|---|
| HU-S1 | Spike: install replace semantics, detection signals, install.sh write order | be | — | spike | BASE, COST | none (notes in `04_dev_HU-S1.md`) | notes give the rename/staging facts, the inotify event list, the current_exe text and the binary/helper write order, each with the command that showed it | S | sonnet | queued | 0 |
| HU-S2a | Spike: exec mechanics (execveat on CLOEXEC fd from both loops, explicit envp, std exec resets, close_range, holder pre_exec, 300-fd SCM_RIGHTS) | be | — | spike, security | BASE, COST | none (notes in `04_dev_HU-S2a.md`; scratch programs in the scratchpad) | notes: each claim with the scratch program output | S | opus | queued | 0 |
| HU-S2b | Spike: children across exec (PDEATHSIG per thread, shim pidfd/getppid, zombie retention, waitid after exec, /proc stat tty fields) | be | — | spike, security | BASE, COST | none (notes in `04_dev_HU-S2b.md`; scratch programs in the scratchpad) | notes: each claim with the scratch program output | S | opus | queued | 0 |
| HU-S3 | Spike: alacritty grid read/write-back, compact size, raw master from a dup'ed fd (resize, tcgetpgrp, TIOCGPTN, waitid) | be | — | spike | BASE, COST | none (notes in `04_dev_HU-S3.md`) | notes with measured encoded sizes and a round-trip result | S | opus | queued | 0 |
| HU-S4 | Spike: vr-remote session freeze/resume feasibility (tier A go/no-go) | be | — | spike | BASE, COST | none (notes in `04_dev_HU-S4.md`) | notes list every piece of session state and how it is resumed and rebuilt, or why not | S | opus | queued | 0 |
| HU-S5 | Spike: --tui terminal state (termios, pending input) and window geometry/clipboard across exec, X11 and Wayland | fe | — | spike, ui | BASE, COST, USER-2 | none (notes in `04_dev_HU-S5.md`) | notes with the escape sequences / termios calls / winit calls that work, per display server | S | sonnet | queued | 0 |
| HU-1 | Handoff skeleton, format and in-flight registry: every `pub mod` line of `handoff/` with stubs (fds, holder, detect, probe, policy, quiesce, exec, adopt, reaper, fallback, rescue); HandoffState/sections/majors/minors/caps (serde, additive, 128 MiB total); frozen v0; durable copy writer/reader/refresh (write new + rename) and the stale sweep; `inflight.rs` real (guards with reason, busy, try_close, reopen); `app_handoff.rs` stub; cli.rs/main.rs dispatch lines for `handoff-hold`, `handoff-probe`, `--handoff` (with `--frontend`, `--detached`), `--handoff-rescue`, `--rescue` calling stubs | fe | — | security | BASE, COST, AC-H11, SEC-H1, SEC-H7, SEC-H13 | `src/handoff/*.rs` (mod.rs + stubs), `src/handoff/format.rs`, `src/handoff/inflight.rs`, `src/app_handoff.rs` (stub), `src/lib.rs` (mod lines), `src/cli.rs`, `src/main.rs` | `cargo test -p vr-ide --lib -- handoff::format handoff::inflight` (round-trip; unknown minor fields ignored; unknown required section refused; caps; v0 frozen fixture; durable file perms/symlink/O_EXCL; refresh keeps perms; try_close fails while a guard lives, enter blocks after close until reopen) | M | opus | queued | 0 |
| HU-2 | Fd transfer and holder: SCM_RIGHTS batches ≤ 253, fds before blob, MSG_CMSG_CLOEXEC, `AdoptedFd` with drop request, fd kinds validated (fstat, SO_DOMAIN/SO_TYPE, TIOCGPTN == recorded pts, tty rdev); holder spawn (fd 3 only, 0-2 on /dev/null, close_range, setsid, signal ignores, comm/argv0 `vrh-hold`, PR_SET_DUMPABLE 0, RLIMIT_CORE 0); socket `<run>/handoff-<pid>.sock` with SEC-O4 checks; adopt peer = SO_PEERCRED pid/uid + constant-time nonce; rescue peer = SEC-H17 checks; states WAIT_ADOPT/SETTLE/RESCUE-wait, ACK1/ACK2/RELEASE; rev 3: only accepted sessions count, refused peers closed at once, pending connections capped (N-R3); dropped fd indexes marked for rescue (N-R5); recorded tty polled, `POLLHUP` then parent death = release (N-R6); SIG_DFL restored and mask cleared before the window-mode rescue exec (N-R2) | fe | HU-1, HU-S2a | security | BASE, COST, AC-H10, AC-H12, SEC-H2, SEC-H3, SEC-H4, SEC-H10, SEC-H17 | `src/handoff/{fds,holder}.rs` | `cargo test -p vr-ide --lib -- handoff::fds handoff::holder` (300 fds round-trip; wrong pid/uid/nonce refused; a child spawned meanwhile has only fds 0-2; holder survives SIGHUP/SIGTERM before ACK1 and is in its own session; exits on ACK2 and on RELEASE without rescue; rescue-wait on parent death without RELEASE; drop request closes its copy; rescue peer on another tty, in a background group, under a vr-ide agent/worker ancestor or with VR_IDE_TEAM_TOKEN refused; 10 refused peers do not use up the rescue slot; tty hang-up then parent death → release, no rescue; dropped indexes reported to the rescue session) | M | opus | queued | 0 |
| HU-3 | Detection and probe: launch path captured at start, inotify + stat poll on its folder, ready rule (install-done marker naming the build, or 10 s quiet), candidate trust checks (owner, modes, regular file, folder modes), version/build compare (older never auto), pinned fd, failed-builds list; `handoff-probe --version` and parse-only mode (blob on stdin, minimal env, no fds, 3 s, output capped); install.sh writes `share/vr-ide/install-done` last | fe | HU-1, HU-S1 | security | BASE, COST, AC-H1, AC-H11, SEC-H6 | `src/handoff/{detect,probe}.rs`, `scripts/install.sh` (marker line) | `cargo test -p vr-ide --lib -- handoff::detect handoff::probe` (rename into place detected once and only after the marker / quiet period; partial write ignored; foreign owner/group-writable refused; older build flagged; swapped file after pin refused; probe garbage/timeout/non-zero refused) | M | opus | queued | 0 |
| HU-4a | Emulator state encoding (rev 3, N-R1; needs HU-S3 evidence): compact per-line encoding; outside the alt screen the active grid only, inside it alt grid → `swap_alt()` → primary; cursor, both saved cursors, modes (DECSET replay), scroll region, tab stops, title; decode into a fresh Term (primary, enter alt, alt grid, saved cursors), or byte replay if HU-S3 shows the API cannot restore a piece | fe | HU-1, HU-S3 | — | BASE, COST, AC-H5, SEC-H7 | `crates/vr-term/src/handoff.rs` (new), `crates/vr-term/src/lib.rs` (mod/export), `crates/vr-term/Cargo.toml` (serde workspace dep; Cargo.lock unchanged) | `cargo test -p vr-term -- handoff` (encode → decode equals the frozen Term cell by cell incl. wide/zero-width/colours, both grids with a vim-like alt screen open, both saved cursors and modes; 10 000-line size bound; hostile blob caps) | M | opus | queued | 0 |
| HU-4b1 | Raw-fd master backend (read/write/resize/tcgetpgrp/TIOCGPTN over an OwnedFd, used by adopted terminals) and pause/resume in place: reader pause at a parsed-chunk boundary, writer drain + leftover input, waiter stops reaping — all by flag + wake, no guard held across ticks; `freeze` producing `FrozenTerm` with a dup'ed master and `resume` (which swaps in a Term decoded from `EmuState`, N-R1) | fe | HU-4a | security | BASE, COST, AC-H5 | `crates/vr-term/src/master.rs` (new), `crates/vr-term/src/lib.rs` (mod line), `crates/vr-term/src/terminal.rs` | `cargo test -p vr-term -- master terminal` (freeze → resume: resumed Term equals the frozen one cell by cell with an alt screen open; `seq` through the byte tap has no gap or repeat, `term()` never blocks during freeze, exit during freeze reported after resume with its code; raw master resize and TIOCGPTN match) | M | opus | queued | 0 |
| HU-4b2 | Terminal adopt: `adopt(FrozenTerm, …, Parent::Yes|No) -> Pending<Terminal>` building without threads, `start()` after commit (reader/writer/waiter threads over the raw master), waiter by waitid (parent) or pidfd (non-parent), SIGWINCH repaint, rescue missing-output marker; no Drop kill on the frozen original; debug-only byte tap | fe | HU-4b1, HU-S2b | security | BASE, COST, AC-H5, SEC-H5 | `crates/vr-term/src/terminal.rs` | `cargo test -p vr-term -- terminal` (freeze+adopt in one process keeps `sleep` alive and the same pid; `seq` across freeze+adopt checksum exact; exit during freeze reported with its code; non-parent adopt sees the exit; nothing read before `start()`) | M | opus | queued | 0 |
| HU-5 | Document freeze/thaw: text when modified, path, encoding, line ending, read_only, saved revision → modified flag, disk snapshot, backing, undo/redo history | fe | HU-1 | — | BASE, COST, AC-H4 | `crates/vr-core/src/{document,history,transaction,selection}.rs`, `crates/vr-core/Cargo.toml` (serde workspace dep) | `cargo test -p vr-core -- handoff` (byte-identical text, CRLF/latin1, undo/redo after thaw, external change still detected, freeze leaves the document unchanged) | M | sonnet | queued | 0 |
| HU-6 | Session and recovery: `session::Keeper` freeze/resume/adopt with the lock fd (writer thread restarted on it); durable buffer copies as recovery entries (local, and remote under `place_prefix`), listed in the handoff, refreshed during settle, removed only after ACK2 (inode-checked); v0 restart reopens recovered buffers as modified tabs; panic-hook hook point ordered so the phase-V fallback exec (main thread) runs before `restore_if_entered` | fe | HU-1 | security | BASE, COST, AC-H10, AC-H11, AC-H12, SEC-H1, SEC-H8, SEC-H13, SEC-H16 | `src/session.rs`, `src/recovery.rs`, `src/session_tests.rs` | `cargo test -p vr-ide --lib -- session recovery` (lock never free across freeze/resume and freeze/adopt in-process; durable copies 0600, refreshed, removed after ACK2 only; remote buffer entry keeps its place key and never yields a local path; v0 reopen; hook order) | M | opus | queued | 0 |
| HU-7 | MCP freeze/resume/adopt: park connection threads before their next frame read; every call thread (overdue included) holds a registry guard; freeze listener fd + connections (fd, grant key, tree, peer pid+start, `initialized`, BufReader leftovers) + grants with tokens (secrets section only); adopt re-validates roots and peers, builds without threads, starts accept/conn threads after commit, never unlinks or re-binds; bridge protocol frozen | fe | HU-1 | security | BASE, COST, AC-H7, SEC-H9, SEC-O4, SEC-O5 | `src/orch/mcp.rs`, `src/orch/mcp_proto.rs` (Session state accessor) | `cargo test -p vr-ide --lib -- orch::mcp` (fake client keeps its connection across freeze/resume and freeze/adopt; a frame sent while parked is answered after adopt; an injected overdue call keeps the registry busy; dead root revoked on adopt; old-build bridge auth line still accepted) | M | opus | queued | 0 |
| HU-8a | Watchdog adopt (waitid-based tracking without `Child`, stall/kill state carried) and worker freeze/resume/adopt (pid, start, session, key, token key, stdin/stdout/stderr fds, partial line + stderr tail, live guard, wall remaining); stop readers at a line boundary | fe | HU-1, HU-S2b | security | BASE, COST, AC-H7, SEC-H5, SEC-O8 | `src/orch/{watchdog,worker}.rs` | `cargo test -p vr-ide --lib -- orch::watchdog orch::worker` (fake worker streams across freeze/resume and freeze/adopt with no line lost/duplicated; exit after adopt reaped with code; adopted group still killed by stop) | M | opus | queued | 0 |
| HU-8b | Heavy run freeze/resume/adopt: id, slot, slot lock fd, shim pid, log path, wall remaining, stall; queued runs re-queued; monitor and waiter rebuilt | fe | HU-8a | security | BASE, COST, AC-H7, AC-H10 | `src/orch/heavy.rs` | `cargo test -p vr-ide --lib -- orch::heavy` (run keeps slot and pid across resume and adopt; run-heavy.sh still blocked; exit code and tail after adopt; wall limit still fires) | S | opus | queued | 0 |
| HU-9a | Orchestrator freeze/resume/adopt: lock fd, boards reopened without reconcile for adopted rows (rescue/lost-holder paths keep the normal crash reconcile), server/workers/heavy/accounts thread state | fe | HU-7, HU-8b, HU-19 | security | BASE, COST, AC-H7, SEC-H8, SEC-O11, SEC-O12 | `src/orch/runtime.rs` | `cargo test -p vr-ide --lib -- orch::runtime` (runtime freeze/resume and freeze/adopt with a fake worker and fake leader client; viewer never takes the lock; no row paused; non-adopted start still reconciles) | M | opus | queued | 0 |
| HU-9b | Tools, merge, lifecycle: pending `ask_user` carried to its leader; `wait_agents` early return; registry guard around every vr-git-write call (lifecycle, tools, merge) and for a whole merge job and a team account switch | fe | HU-9a | security | BASE, COST, AC-H7, AC-H14, SEC-O11 | `src/orch/{tools,merge,lifecycle}.rs` | `cargo test -p vr-ide --lib -- orch::tools orch::merge orch::lifecycle` (ask answer reaches only its leader after adopt; wait_agents returns early; a vr-git-write call and a merge job each make `busy()` name their reason; a call blocked at `enter()` after close has made no change) | M | opus | queued | 0 |
| HU-11 | Terminal panel freeze/resume/adopt: TermTab (frozen terminal, shell, cwd, scroll, login hold fd, FR-25 ssh session, connect login label, remote flag), panel layout; session-only predicate (rev 3, B-R1: the PTY's session holds the shell alone, from `/proc/*/stat` `session` field; no background job, no other process) | fe | HU-4b2 | — | BASE, COST, AC-H5, AC-H10 | `src/commands/terminal.rs` | `cargo test -p vr-ide --lib -- terminal` (tabs, order, active, login hold kept across resume and adopt; session-only predicate: bare shell true, `sleep 1000 &` false, foreground job false, `setsid` child of the shell not counted) | S | sonnet | queued | 0 |
| HU-10 | AI panel freeze/resume/adopt: sessions (TermTab via HU-11, tool, account + hold fd, root, label, mode, serial, changes lock fd + records + banner, notify, usage file, limit/auto-switch state, team flag, conversation id), board/agent view; registry guard while a USER-7 switch runs; quiet ≥ 10 s predicate | fe | HU-11, HU-19 | security | BASE, COST, AC-H6, AC-H10, USER-7 | `src/ai/handoff.rs` (new), `src/ai/mod.rs` (mod line + 2 accessors) | `cargo test -p vr-ide --lib -- ai::handoff` (fake claude keeps pid; hold refuses removal across the switch; switch-in-progress makes `busy()` name it; quiet predicate) | M | opus | queued | 0 |
| HU-12a | vr-remote freeze/resume/adopt (tier A, scope from HU-S4): quiesced Session state, transport pipes, ssh channel pid via process.rs waiter adopt; protocol-version check; rev 3: a remote "session holds only the shell" query only if HU-S4 shows it fits the helper protocol without a new major, otherwise none (tier B then stays manual) | be | HU-S4, HU-1 | security | BASE, COST, AC-H8, SEC-H5, SEC-R16 | `crates/vr-remote/src/{session,transport,pty,supervisor}.rs`, `crates/vr-remote/src/ssh/process.rs` | `cargo test -p vr-remote` (testkit helper: PTY stream continues across freeze/resume and freeze/adopt; incompatible version refused) | M | opus | queued | 0 |
| HU-12b | Remote window wiring: tier A adoption; tier B code rule (rev 3, B-R1: automatic only when the HU-12a session query says every remote terminal's session holds its shell alone and remote AI sessions are quiet ≥ 10 s; without the query never automatic, defer reason "remote terminals would restart (N)"; on `ctrl+f10`/palette reconnect through the kept master, PTYs restarted in their folders); registry guard for remote connect/reconnect and remote saves; control folder carried; fence rules kept (no local path from a remote blob) | fe | HU-12a, HU-11, HU-6, HU-19 | security | BASE, COST, AC-H8, SEC-H7, SEC-H16, SEC-R9 | `src/remote/{mod,lifecycle,connect}.rs`, `src/remote_lifecycle_tests.rs` | `cargo test -p vr-ide --lib -- remote`; `cargo test -p vr-ide --test remote_guard` (no query → tier-B window never upgrades by itself and names the count; with the query a remote `sleep 1000 &` defers; ctrl+f10 restarts with no password prompt; unsaved remote buffer reopens only for its place) | M | opus | queued | 0 |
| HU-13a | Window frontend: geometry/maximized/monitor saved and applied to the new window (X11; Wayland size + maximized), clipboard text carried and re-owned; rev 3 (B-R2): on Wayland request an xdg-activation token in quiesce (`WindowExtStartupNotify::request_activation_token`, winit 0.30), carry it, create the new window `with_activation_token`; expose "focused, no token" to the policy | fe | HU-S5, HU-1, HU-19 | ui | BASE, COST, REAL, AC-H9, USER-2 | `src/window_frontend.rs`, `crates/vr-window/src/{app.rs,app/x11.rs}` | `cargo test -p vr-ide --lib -- window_frontend` (token carried into the window attributes; no token + focused reported); `cargo test -p vr-window`; real build check in HU-18 (Wayland focus kept with a token) | M | sonnet | queued | 0 |
| HU-13b | --tui frontend: termios captured in `enter_terminal` before raw mode, carried and restored with rustix on exit; "already entered" start (no re-entry flash, `enable_raw_mode` not called on the raw tty); keyboard flags popped before exec and pushed once after; input frozen after an empty poll; IN_TERMINAL/recovery tui flag set on adopt; rev 3 (N-R6): SIGTERM/SIGHUP flag handler (no SIG_IGN) leading to the normal exit path, so RELEASE is sent | fe | HU-S5, HU-1 | ui | BASE, COST, REAL, AC-H9, USER-2 | `src/frontend.rs` | `cargo test -p vr-ide --lib -- frontend` (termios round-trip under a PTY: echo/icanon back after quit; flags pushed once; no pending event dropped; SIGHUP sets the flag and the loop exits through the normal path); real build check in HU-18 | S | sonnet | queued | 0 |
| HU-19 | Stable exe path: the launch path captured at start (HU-3) replaces `current_exe()` everywhere outside the capture: usage helper, leader config, helper lookup, desktop entry, `orch/runtime.rs` worker_env, window menu entry, `main.rs` leave_terminal; grep test that `current_exe()` appears only in the capture | fe | HU-3 | — | BASE, COST | `src/ai/mod.rs` (usage_exe fallback), `src/ai/team_start.rs`, `src/remote/connect.rs` (exe_dir), `src/desktop.rs`, `src/orch/runtime.rs` (1 line), `src/window_frontend.rs` (1 line), `src/main.rs` (1 line), `src/place_audit_tests.rs` (grep test) | `cargo test -p vr-ide --lib -- ai:: desktop remote::connect place_audit` (replaced exe → path without " (deleted)"; grep test) | S | sonnet | queued | 0 |
| HU-20 | App/workspace/editor-view state: `app_handoff::freeze` (editor views: cursor, selections, scroll, read/edit mode; tabs and active tab per pane; explorer expanded/selected; find bar, search panel and replace queries; layout; transient popups closed) and `App::from_handoff` (no fresh doc loads; `start_watcher`, `watch_root`, `start_index`, `start_git`, `remember_workspace` started after commit); registry guards for pending local saves and project replace; the 4 accessor files (`workspace.rs`, `commands/{find,search,explorer}.rs`) get one-line accessors only, else the row splits into freeze and from_handoff (review re-check B6) | fe | HU-1, HU-5 | — | BASE, COST, AC-H4 | `src/app_handoff.rs`, `src/app.rs` (constructor + guard lines), `src/app_workspace.rs`, `src/workspace.rs` (accessors), `src/commands/{find,search,explorer}.rs` (state accessors) | `cargo test -p vr-ide --lib -- app_handoff` (cursor/selection/scroll/mode/active tab/explorer/queries identical after freeze → from_handoff; popups closed; watcher/index/git started once; pending save makes `busy()` name it) | M | opus | queued | 0 |
| HU-14a | Old side: policy-driven trigger hook, quiesce barrier over the registry with the 10 s limit, freeze collection over every module, durable copy, probe, holder, pinned execveat with explicit envp from the main thread only (gettid == getpid), `resume` of every module on any failure before exec; quit during quiesce cancels; one call line in event_loop.rs (main thread) | fe | HU-2, HU-3, HU-5, HU-6, HU-9b, HU-10, HU-12b, HU-13a, HU-13b, HU-19, HU-20 | security | BASE, COST, AC-H3, AC-H12, AC-H14, SEC-H2, SEC-H3, SEC-H6, SEC-H12 | `src/handoff/{quiesce,exec}.rs`, `src/event_loop.rs` (1 line), `src/window_frontend.rs` (1 line) | `cargo test -p vr-ide --lib -- handoff::quiesce handoff::exec` (each defer reason; 10 s timeout resumes; each pre-exec failure incl. holder death resumes with terminals, MCP and workers intact; env never set with set_var; exec refused off the main thread) | M | opus | queued | 0 |
| HU-14b | New side: `--handoff` branch before launch logic (frontend/detached from argv, login PATH from blob), orphan list first, phase V (validate + build, no thread/read/reap/draw), ACK1 = commit, `start()` of every module, settle refresh, ACK2 by a 30 s wall-clock timer wake + one completed frame (N-R7), RELEASE from `exit`/`exit_with`/SIGTERM/normal return, per-pid orphan reaper, lost-holder floor path (normal start, shim groups ended, loss notice) | fe | HU-14a, HU-S2b | security | BASE, COST, AC-H3, AC-H12, AC-H13, SEC-H3, SEC-H4, SEC-H5 | `src/handoff/{adopt,reaper}.rs`, `src/main.rs` (adopt branch), `src/app.rs` (1 line), `src/event_loop.rs` (RELEASE calls) | `cargo test -p vr-ide --lib -- handoff::adopt handoff::reaper` (child spawned after adoption keeps its own status; nothing started before ACK1; quit before ACK2 sends RELEASE; lost holder → normal start with recovery and shim groups ended; ACK2 sent on an idle loop with no input; fd/thread counts equal after 3 in-process cycles) | M | opus | queued | 0 |
| HU-14c | Fallback and failed builds: phase-V `Err`/panic → exec of the old binary (old-exe fd, explicit envp, main thread only; a panic elsewhere asks the main thread) via the HU-6 hook point; per-entry adoption mode with one notice; unparsable blob → normal start + loss notice; failed-build marking (dev, ino, size, mtime, build id), no loop | fe | HU-14b | security | BASE, COST, AC-H12, SEC-H11 | `src/handoff/fallback.rs` | `cargo test -p vr-ide --lib -- handoff::fallback` (injected phase-V panic → fallback once, no loop, no repeated notice; a bad entry is skipped and named, the rest adopted; no fallback after ACK1) | M | opus | queued | 0 |
| HU-15 | Rescue: holder RESCUE → window mode execs the old binary `--handoff-rescue` (non-parent adopt, per-entry, pidfd waiters, missing-output marker, runtime with normal crash reconcile, fresh MCP socket); --tui writes the one hint line to the recorded tty and serves the next plain `vr-ide` started on that tty (`--rescue` alias) under SEC-H17 for 10 min; rev 3: `--handoff-rescue` re-checks SIG_DFL and an empty mask first (N-R2); entries with dropped fds skipped (N-R5); the rescuing start applies its own arguments as an `open` after the rescue (N-R8); a plain start on another tty names the tty and the deadline and starts normally (N-R6) | fe | HU-14c | security | BASE, COST, AC-H12, SEC-H10, SEC-H17 | `src/handoff/rescue.rs`, `src/main.rs` (1 call line in the plain start path) | `cargo test -p vr-ide --lib -- handoff::rescue` (SIGKILL of the adopter before ACK2: shell survives and is reattached; plain start on the same tty rescues; a `vr-ide --tui` nested in a vr-ide terminal tab rescues; a caller on another tty or under a vr-ide agent/worker refused; a shell started in a rescued window gets ctrl+c (SIGINT default); a tab closed before the crash is skipped, not refused; `vr-ide <folder>` rescues then opens the folder; timeout closes and leaves recovery) | M | opus | queued | 0 |
| HU-16 | Policy, command, notice, setting, keys: `policy.rs` pure decision (auto/notify/off, idle 5 s, IME, login prompt, defer reasons, older build, tier-B allowed only under the session-only rule, focused Wayland window without token defers, v0 never automatic — rev 3 B-R1/B-R2) — default `auto`; "vr-ide: Upgrade Now" (`ctrl+f10`), "vr-ide: Restart With Session Restore" (palette only), notice after an automatic upgrade, status line with the defer reason; i18n en/vi; keymap table | fe | HU-3, HU-14a | ui | BASE, COST, AC-H1, AC-H2, AC-H11, USER-5, USER-2, USER-13 | `src/handoff/policy.rs`, `src/commands/upgrade.rs` (new), `src/commands/mod.rs` (mod line), `src/commands/registry.rs`, `crates/vr-config/defaults/keymap.toml`, `crates/vr-config/defaults/*.toml` + `crates/vr-config/src/*` (setting), `src/i18n/*` (en/vi), snapshots | `cargo test -p vr-ide --lib -- handoff::policy upgrade place_audit`; `cargo test -p vr-config`; policy table test (every condition holds back auto and names itself; background job in a terminal session blocks a tier-B restart; incompatible format → notice, never v0; focused Wayland without token → "window focused", unfocused or with token → upgrade); snapshot of the notice and status line 120x40 + 80x24 | M | opus | queued | 0 |
| HU-17 | End-to-end tests: install two copies by rename + marker (debug-only `VR_IDE_HANDOFF_TEST_BUILD_ID` override), --tui under a PTY harness, auto and ctrl+f10; asserts AC-H3/H4/H5/H7/H10/H13; debug-only fault injection per stage for AC-H12 incl. holder killed after exec, panic after ACK1, quit before ACK2 | fe | HU-15, HU-16 | security | BASE, COST, AC-H3…AC-H13 | `crates/vr-ide/tests/hot_upgrade.rs` (new) | `cargo test -p vr-ide --test hot_upgrade` | M | opus | queued | 0 |
| HU-18 | Docs and real QC: docs (commands, keymap, a hot-upgrade section in README/docs, Wayland outcome), install.sh final line mentions the automatic switch and ctrl+f10; QC on a real build: window (X11) and --tui, real claude session and a real team run across the upgrade, USER-7 limit switch after an upgrade with the real limit screen, remote window tier A/B, rescue after a kill | fe | HU-17 | — | BASE, REAL, AC-H1…AC-H14, USER-2, USER-7 | `README.md`, `docs/commands.md`, `docs/keymap.md`, `docs/team.md`, `scripts/install.sh` (one echo line) | qc flow (05_qc_report) | S | sonnet | queued | 0 |

## Notes
- Disjoint files: HU-1 owns lib.rs, cli.rs, main.rs dispatch, handoff/mod.rs and the stubs; later rows fill their own
  stub files. main.rs after HU-1: HU-19 (1 line) → HU-14b (adopt branch) → HU-15 (1 call line), in dependency order.
  window_frontend.rs: HU-19 (1 line) → HU-13a → HU-14a (1 line). event_loop.rs: HU-14a (1 line) → HU-14b (RELEASE
  calls). app.rs: HU-20 → HU-14b (1 line). orch/runtime.rs: HU-19 (1 line) → HU-9a. ai/mod.rs: HU-19 → HU-10.
  remote/connect.rs: HU-19 → HU-12b. recovery.rs: HU-6 adds the panic-hook hook point HU-14c uses. install.sh: HU-3
  (marker) → HU-18 (echo line).
- Defer predicates live with their owners (N13): MCP call threads HU-7; vr-git-write calls, merge job, team account
  switch HU-9b; USER-7 switch HU-10; remote connect and remote saves HU-12b; local saves and project replace HU-20;
  previous upgrade settling HU-14b. All go through `handoff::inflight` (HU-1).
- No new crate (rustix `net`, `fs`, `process`, `termios`, `event` already in use; serde/serde_json workspace deps). A row
  that needs one asks the leader first. Cargo.lock should not change.
- Place sweep (R35): holder, probe and rescue spawn points get `// place:` tags in HU-2/HU-3/HU-15.
- Decisions (D115, leader, user away, confirm-on-return): D-H1 default `upgrade.auto = auto` under the code rules
  (rev 1 had `notify`); D-H2 (rev 3, D115-19) tier-B remote windows upgrade by themselves only under the session-only rule through a remote
query, otherwise they defer until `ctrl+f10` (no confirm dialog); v0 palette-only; D115-20 no automatic recreation of a
focused Wayland window without an activation token; D-H3 a hard
  crash of the new image ends workers through their shims (SEC-O8 kept) and they resume by session id; D-H4 `ctrl+f10`
  for Upgrade Now (USER-5 rewritten: window is the reference, F10 no longer excluded).
