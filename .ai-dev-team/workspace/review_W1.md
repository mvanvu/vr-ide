# Review W1 (code + security) — commit e12738d (worktree w1)

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/Cargo.toml | read |
| crates/vr-ide/src/cli.rs | read |
| crates/vr-ide/src/detach.rs | read (whole file) |
| crates/vr-ide/src/detach_tests.rs | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/main.rs | read (whole file) |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-ide/src/window_frontend.rs | read (diff + `start`/`step`/`run`) |
| crates/vr-ide/src/window_frontend_tests.rs | read |

Followed contracts: vr-window `run`/`Runner::finish` (Err only before the window started: holds), session `take_lock` (flock, released on exit), `ai::restore::from_session`, portable-pty `openpty` (glibc, O_NOCTTY: the new session leader acquires no controlling tty from a terminal tab), `desktop::refresh_database_with` (null stdio), rustix 1.1.6 `io::dup` docs.

## Findings

[minor / security low] crates/vr-ide/src/detach.rs:200-215 — CWE-59 window log opened without the project's hardening (+ BASE-16)
Data path: `vr_config::state_dir()` (`VR_IDE_STATE_DIR`, or `./.vr-ide` in the cwd when there is no home) → `OpenOptions::create().append()` follows a link, accepts any file type and owner, keeps a pre-existing wider mode; `create_dir_all` makes the state dir with the umask mode.
Exploit: only where the state dir is writable by someone else (the `./.vr-ide` fallback inside a cloned repo): a planted `window.log` link gets the IDE's stderr appended to its target; a FIFO there blocks `open` inside `window_shown` → frozen window at the first frame and the launcher still holding the terminal. Same-user state dir: no boundary crossed.
Fix: copy the existing pattern — `O_NOFOLLOW` (+ `O_NONBLOCK` against a FIFO), regular-file and owner check, `fchmod 0600` when the mode differs (vr-server/src/log.rs:41 `open_file`; session.rs:992 `take_lock`), and `recovery::create_private_dir` instead of `create_dir_all`. It also gives detach.rs the "runtime check of its own" the LOCAL_STATE exemption (place_audit_tests.rs:37) assumes.

[minor] crates/vr-ide/src/detach.rs:162 — report-pipe dup is not close-on-exec
Scenario: `rustix::io::dup` does not set `O_CLOEXEC` (its docs); a process spawned by another thread between line 162 and the end of `window_shown` (an AI restart, a background helper) inherits the pipe's write end as fd ≥ 3 for its whole life. No hang today (the launcher stopped reading at the report), but it is exactly the leak the brief asked about, and the rest of the crate keeps CLOEXEC (vr-term terminal.rs:852).
Fix: `rustix::io::fcntl_dupfd_cloexec(io::stdout(), 3)`.

[minor] crates/vr-ide/src/detach.rs:76-78 — one non-UTF-8 line ends the report read
Scenario: the window process writes a non-UTF-8 line to stdout before its first frame → `lines()` yields `Err` → `None` → `launch` blocks in `child.wait()` while the window runs: the terminal stays held until the window closes (the original bug), and the dropped read end makes any later pre-show `println!` panic on EPIPE. No current writer of such a line is known, hence minor.
Fix: `read_until(b'\n')` on bytes, compare against the byte markers, echo raw bytes.

[minor, uncertain] crates/vr-ide/src/main.rs:108-132,155 — start error found only after the session restore
Scenario: `vr-ide --session` from ssh/tmux with a stale `DISPLAY` → the window process locks the session, restores terminals and resumes saved AI conversations (`claude --resume <id>`), then `run` fails → `exit(3)` hangs them up within ms → the launcher resumes them again. Before W1 the fallback reused the same `App`. Impact on the agent's own transcript is not verified.
Fix: in the window process, try the display connection (or `EventLoop::new`) before `session::start`, and report `start_error` from there.

Checked, no defect: argv passed as OsString to `current_exe()` without a shell (spaces / non-UTF-8 survive), env and cwd inherited; `--detached-window` only honoured as first argument, absent from usage, misuse only yields a foreground window with a log; launcher killed before the report → window survives (own session, SIGPIPE ignored, report write error ignored), reparented, no zombie; launcher exits after the report, which is written after the dup2 (no later terminal writes); panic before the first frame → message on the terminal, launcher exits with 101; SIGTERM path and recovery unchanged (handlers registered at the first step as before); desktop `--session` (no tty) and `--tui` not detached; smoke runs not detached; Cargo feature `stdio` on the existing rustix, lock unchanged (no audit needed); LOCAL_STATE entry justified (own stdio and own log).

Note: extra.txt's `--foreground` block has a broken `ps` call (wrong pid, empty sid/tty); the claim rests on "gone after ctrl+c", which suffices.

## Rule check W1
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to crates/vr-ide; extra files (detach.rs, tests, lib.rs, place_audit, Cargo.toml) listed and needed |
| BASE-2 | pass | no contract change; usage text gains `[--foreground]` only |
| BASE-6 | pass | English; comments explain why |
| BASE-8 | pass | feature of an existing dependency, Cargo.lock unchanged |
| BASE-9 | pass | no shell, argv as OsString; log 0600 on create (hardening gap filed as low) |
| BASE-16 | fail (minor) | `create_dir_all` instead of `recovery::create_private_dir`; hardened log open exists (finding 1) |
| BASE-21 | pass | no secrets in artifacts |
| BASE-22 | pass | `detach.rs` / `detach_tests.rs`, flags follow `--tui` style |
| BASE-23 | pass | terminal, `--session`, desktop (unit), `--foreground`, `--tui`, start error, two launches (repro-after.txt, extra.txt, extra/nodisplay.log) |
| BASE-25 | pass | guard.log exit 0 |
| BASE-32 | pass | D95 kept; FR-1 C1 test comments updated |
| BASE-35 | pass | USER-4: nothing outside vr-ide changed |
| BASE-37 | pass | real pty shell before/after (repro-before.txt, repro-after.txt) |
| BASE-38 | pass | rustfmt on own files |
| BASE-46 | pass | after-repro on target-w1 binary 14:11:30 |
| BASE-48 | pass | ps / readlink /proc fd / kill -0 output in repro-after.txt |
| D95 | pass | prompt returns, ctrl+c and hangup leave the window, SIGTERM quits, start errors on the terminal, `--tui` unchanged |
| BASE-7, 12, 20, 26, 27, 28, 30, 33, 36, 39, 42, 44, 45, 47 | n-o | not exercised by this task |

## Verdict
APPROVED (4 minor / low findings, none blocking)

## Round 1 re-check (uncommitted diff on e12738d)

### Files read
| File | Status |
|---|---|
| crates/vr-ide/src/detach.rs | read |
| crates/vr-ide/src/detach_tests.rs | read (+5 tests) |
| crates/vr-ide/src/main.rs | read (lines 57-180) |
| crates/vr-ide/src/window_frontend.rs | read |
| crates/vr-window/src/app.rs | read (connect / Display / run_on, x11 hook) |

### Earlier findings
| # | Finding | Status | Evidence |
|---|---|---|---|
| 1 | open_log hardening | closed | detach.rs:219-251: `recovery::create_private_dir` (new dir 0700), `O_NOFOLLOW\|O_NONBLOCK` (FIFO without a reader gives ENXIO, with one fails the regular-file check), regular file + `geteuid` owner check, fchmod 0600 when wider; `leave_terminal` still falls back to `/dev/null` on any `Err`. Tests: link, FIFO (5 s timeout), wide mode, new dir; red on e12738d in qp/red.log, green in qp/green.log (13/0) |
| 2 | dup without CLOEXEC | closed | `report_pipe()` = `fcntl_dupfd_cloexec(stdout, 3)`; test reads `FD_CLOEXEC` |
| 3 | non-UTF-8 line ends the read | closed | `read_until(b'\n')` on bytes (`Interrupted` is retried by std), byte markers, raw echo, lossy reason; test with `\xff\xfe` and a lone `\xc3` |
| 4 | start error after the restore | closed for the scenario | main.rs:94-109: `vr_window::app::connect()` runs before `install_panic_hook`, `session::start`, `App::load_workspace`, terminal and AI restore; window process → `start_error` → exit 3 before any lock or spawn; `--foreground` / desktop → `window = false` before the App exists. The launcher that took the detached route never connects (`window = false` on `Err`, `exit` on success) |

### connect() / Display::run split
- `vr_window::app::run` is still `connect()?.run(..)`, same behaviour; no other caller in the workspace (grep), vr-window tests 83/0 (qp/vr-window.log). `connect` keeps `EventLoop::new` on the main thread and installs the X11 IO handler right after, as before.
- `if let Some(display)` replaces `if window`: with the feature on, `window` true ⇔ `display` is `Some` at that point. Without the feature, every use of `display` is behind `cfg(feature = "window")` (static check only; the guard builds with default features).
- Between connect and `Display::run` the X11 hook is not yet registered (`on_x11_connection_lost` moved later). libX11 only notices a lost server on I/O, which an idle connection does not do, and no unsaved buffer exists yet. No defect.

### What was left unchanged: failure inside Display::run after connect
[minor, accepted residual] main.rs:171 `Err(e) if detach::is_child()`. A display that answers but refuses the window (`create_window` or softbuffer surface error, or the event loop failing before `resumed`) still sends the window process to `start_error` after the session restore, so saved AI conversations are resumed twice (the first copy is hung up). This is acceptable as it stands:
- it takes a display that connects and then refuses a window: rare and outside the stale-DISPLAY case;
- it is built into the two-process design: the window process cannot hand its `App` to the launcher;
- the impact on the agent's own transcript is uncertain, not shown to be data loss.
The leader can note it as known. The only full fix is to move terminal and AI restore after the first frame in the window process, which is a larger change than this task. It does not block the task.

No new findings. Note: O_NONBLOCK stays on the log's open file description after dup2 to fds 1/2. On a regular file it has no effect.

### Verdict (round 1)
APPROVED
