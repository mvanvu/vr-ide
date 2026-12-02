# Review R18 — Client PTY (code + security)

Scope: commit 679262b on r18-task (`git show 679262b`), worktree /home/rainy/DEV/vr-ide/.claude/worktrees/r18 (clean). Inputs read: 04_dev_R18.md, board rows R18/R24/R10b, AC-R9/R10/R15 (01_spec-remote.md), SEC-R19/SEC-R29 (02_threat-model-remote.md), D32/D41/D78. Callees followed: session.rs (Outbox, end(), dispatch, Stream, Canceller), remote.rs (session/shutdown), vr-server conn.rs on_input / late frames, vr-server pty.rs input loop + client_var_allowed, vr-term link.rs PtyControl, vr-ide uses of `pid()`/`foreground_pgid()`.

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
| File | Status |
|---|---|
| crates/vr-remote/src/pty.rs | read |
| crates/vr-remote/src/session.rs (diff + Stream/Slot/end/dispatch context) | read |
| crates/vr-remote/tests/pty.rs | read |

## Findings

[minor] crates/vr-remote/src/session.rs:1083-1100: StreamSender's check and its push do not happen together (TOCTOU)
Scenario: `live()` sees the slot open, then `push_bulk` blocks behind a full 1 MiB bulk queue. Meanwhile the PtyExit `Res` removes the slot, and the Data frame still goes out after the answer. The helper drops late frames (vr-server conn.rs:775, 1304), so this causes no failure today. D78's "no send after answer" is therefore best effort, not a guarantee.
Fix: say "best effort; the helper ignores late frames" in the doc comment, or check the slot again inside `push_bulk` under `st` (not required).

[minor] crates/vr-remote/src/pty.rs:296-302 with session.rs:350-372: a drop can hide an exit answer that already arrived
Scenario: the program exits and its `PtyExit` is in the stream's channel. The ssh link drops before the output pump reads it. `Shared::end` runs the watcher, the status becomes `ConnectionLost`, and the first end wins, so the queued `Exited(n)` is lost. The tab offers "Enter to restart" for a program that had finished. This needs a window of a few milliseconds and only changes the label.
Fix: optional. Before setting `ConnectionLost` in the watcher, have the output pump (or `wait`) prefer a queued `Done`. Or accept it and note it on R24.

[minor] crates/vr-remote/src/pty.rs:296: one watcher per PTY that is never removed (open item)
Each spawn adds an `Arc<closure{Weak}>` (tens of bytes) to `State.watchers` for the session's lifetime. Growth is bounded by the number of spawns in one connection, the cost is negligible, and every closure does nothing once its PtyState is gone. **Judged acceptable.** If wanted later: prune dead watchers on `on_state`, or return a token that removes the watcher.

### Judgement of the open items
- **Paste over 1 MiB ends the program**: this is the helper's P-12 behaviour (vr-server pty.rs:610-617). The client cannot pace input because the helper sends no input credit. Accepted as the rider already written on R24's row. It is still a user-visible failure (the shell ends), so R24 must not close without fixing it.
- **Watcher growth**: acceptable (see above).
- **Note for R24 (outside R18)**: `PtyControl::pid()` correctly returns the **server** pid (link.rs:37 contract). But vr-ide reads local `/proc/<pid>/cwd` (vr-ide/src/session.rs:755) and `/proc/<pgid>/comm` (vr-ide/src/commands/terminal.rs:158) for any running tab. For a remote tab these read an unrelated **local** process: a wrong saved cwd and a wrong foreground name. R24 must skip these reads for remote tabs. Proposed rider for R24.

### Focus checks with no finding
- **Threads and fds on every end path.** Exit: the pump drops the writer (EOF). The control worker ends when RemotePty is dropped. The input pump ends at EOF or a failed send. Tab close: `Canceller` → `Cancelled` → the pump ends, and a pipe write that fails keeps draining with credit. Drop: `end()` fails every slot and closes the outbox (`push_bulk` wakes up). A thread spawn that fails part-way drops the stream or control, which cancels. No deadlock: PtyState's lock is never held across session locks, and watchers run outside `st`.
- **Credit.** Credit goes back only after `write_all`. The invariant `server credit + in flight + owed = 256 KiB` with `owed < 64 KiB` means the pump can never get stuck. At most 4 Credit frames per 256 KiB, against the 16-frame inbox.
- **SEC-R19.** The client's name list matches `client_var_allowed` exactly. The value whitelist removes paths and secrets. Sorting before the 32-entry cut keeps COLORTERM and LANG. TERM is never sent.
- **PtyRequest dir.** An absolute dir gives OpenRoot, then `RootLease` closes it on every path (start, refusal, timeout, open error). A relative dir gives `Invalid` before anything is sent.
- **which / try_which.** At most 8 names. Relative server answers are dropped.
- **Exit codes.** code → `Exited(code)`, signal → `Exited(128+n)`, otherwise -1. `Disconnected` → `ConnectionLost`.
- **StreamSender.** Weak reference, limited to Write/PTY streams, ids never reused (`next_id` only grows).

## Rule check R18
| Rule | Result | Evidence (checked by reviewer) |
|---|---|---|
| AC-R9 | pass (client part) | pty.rs:274-326 stream/pumps, Drop→cancel :206-212; tests login shell/stty/colours, attach+drop → pid gone; the workspace folder on the server waits for R10b (its row covers PtyOpen roots) |
| AC-R10 | pass (client part) | Agent argv passed unchanged (test :371-417), NoTool surfaced (:427-454), which only on absolute entries (:349-356, :813-820) |
| AC-R15 | pass (client part) | watcher :296-302 + Disconnected→ConnectionLost :426-429; tests ConnectionLost < 2 s even while the pump is stuck (:571-607, M1 red), spawn → Disconnected |
| SEC-R19 | pass | `env_allowed` = server `client_var_allowed`; `value_allowed` :82-86; frame canary test :320-368 (M2 red) |
| SEC-R29 | pass | credit only after the pipe write :396-407 (M3/M3b red); 17th PTY Busy (session.rs open); queue peak ≤ 256 KiB test |
| BASE-1 | pass | 3 files; session.rs covered by D78 |
| BASE-2 | pass | signatures/stream shape as in the plan; deviations listed |
| BASE-3 | pass | qa-artifacts/R18/mutation.log M1–M5, M3b red, RESTORED-IDENTICAL |
| BASE-4 | pass | real command output in the notes (pty 14, package per binary, guard) |
| BASE-9 | pass | env/dir/which checked at the boundary |
| BASE-16 | pass | reuses open_root/close_root/CALL_DEADLINE/Canceller; the allow-list re-implemented because vr-server is a dev-only dependency (justified) |
| BASE-23 | pass | every entry path tested |
| BASE-25 | pass | guard run as written (notes) |
| BASE-38 | pass | rustfmt on changed files only |
| BASE-50 | pass | reviewer changed nothing in the tree |


Round 1 verdict: APPROVED

## Re-review R18 — quick pass 1 (worktree r18q, uncommitted, base master 4608386)

Scope: `git -C /home/rainy/DEV/vr-ide/.claude/worktrees/r18q diff` — crates/vr-remote/src/pty.rs, crates/vr-remote/src/session.rs, crates/vr-remote/tests/pty.rs (all read; `git diff --stat master` lists only these 3 files and 57 changed lines, nothing else changed).

### Earlier findings
- minor 1 (StreamSender TOCTOU): **fixed** by documenting it (session.rs:1098-1100). Wording is slightly off: the comment says "the session drops late frames", but the client session queues and sends them. It is the **helper** that drops them (vr-server conn.rs:775). Fix it in the comment when convenient (not blocking).
- minor 2 (exit hidden by a drop): **fixed**. No ordering hole:
  - `dispatch` holds `sh.st` for the whole `Res` arm. It sets `answered` (Release) and queues `Done` before releasing the lock.
  - `Shared::end` takes the same lock to leave `Connected`, and only then runs the watchers. So an answer dispatched before the drop is always visible to the watcher (Acquire, plus the lock's happens-before).
  - An answer that would come after `end` finds no slot and is never delivered, so `ConnectionLost` is correct then.
  - The pump then gets `Done`: the `Res` arm removed the slot, so `end` sends it no `Fail`. `recv_inner`'s path for a session that is not connected skips queued Data and returns `Done`.
  - The new test `an_exit_that_arrived_before_the_drop_is_reported_as_the_exit` exercises exactly this, with the pump stuck on a full pipe.
  - Remaining edge (minor, label only, not blocking): `answered` is set only for `Item::Done`. If the helper answers with an error (e.g. `Busy("input queue full")`) just before a drop, the tab still shows "connection lost" instead of an exit. Restarting is right in both cases.

### New finding
[minor] crates/vr-remote/tests/pty.rs:416-417 (with :420-429): the tolerance covers only one order of the race, so the flake stays
Scenario: `drop(link)` drops `PtyLink`'s fields in declaration order: `output`, then `input`, then `control` (vr-term link.rs:44-48). Closing `input` wakes the input pump, which calls `send_end`. If it wins the race against `RemotePty::drop` (the cancel), the `End` is popped before the `Cancel`. `assert_eq!(f.recv(), Some(Cancel))` at :417 then fails. The new tolerance at :423-429 only accepts an `End` that comes *after* the Cancel. Both orders are harmless, because the helper ignores a late `End`. So the tolerance hides no defect, but the test can still flake under load.
Fix: in the test, drop `control` before `input` (`let PtyLink { output, input, control } = link; drop(control); drop(input); drop(output);`). Or accept at most one `End { stream: pty }` on either side of the `Cancel`.

The tolerance itself is tight enough: it allows only `End` for the first PTY's stream id. Any frame from the relative-dir spawn (which must send nothing) still fails the test.

## Rule check R18 (re-review)
| Rule | Result | Evidence |
|---|---|---|
| AC-R15 | pass | watcher still sets ConnectionLost at once for unanswered streams (:296-305); answered exit reported as the exit (new test) |
| SEC-R29 | pass | credit path unchanged |
| SEC-R19 | pass | unchanged |
| BASE-1 | pass | only the 3 R18 files |
| BASE-3 | pass | new test reported red→green by the developer (no mutation log for this round seen; the test's logic fails without the `answered` check, verified by reading) |
| BASE-50 | pass | reviewer changed nothing in either tree |

APPROVED

## R18 quick-pass re-check
Scope: `git diff 4608386..c5f2938` on r18q (commits 5d426e5, c5f2938; branch also has merge 2ebc210). Files read: crates/vr-remote/src/pty.rs, src/session.rs, tests/pty.rs (all read, full diff).

### Earlier findings
- minor (StreamSender comment said "the session drops late frames"): fixed, session.rs:1098-1100 now says "the helper drops late frames".
- minor (start-folder test flakes on End before Cancel): fixed (5d426e5). tests/pty.rs:417-439 accepts one `End { stream: pty }` before the Cancel, then requires the Cancel. It accepts one more End in the 300 ms window after the relative-dir spawn. Any other frame still fails the assert, and `ends <= 1` caps the total. The AC is still proved: the Cancel must arrive, there is at most one End, and the relative-folder spawn sends nothing else. Both End orders are harmless because the helper ignores a late End.
  - Nit, not blocking: `ends` counts only the first stream's End. That is right here, since the relative spawn has no stream.

### Flake fix (c5f2938)
The root cause holds. With both socket halves shut down, the client's next credit write fails with EPIPE. `writer_main` then ends the session as `Dropped` before the reader reaches the queued Res. That is a lost link, not an exit that came first, so `ConnectionLost` was the correct product answer and the test was wrong. `shutdown(Write)` matches a real server's behaviour after an exit: the reader gets the Res first, `dispatch` sets `answered` under the lock, and EOF then ends the session. The same ordering argument as in the earlier re-review applies. The test still fails if the `answered` check is mutated out (developer red proof from pass 1, same code path). The `drop(f)` at the end is fine.

### FR-6 (a write failure ends the session without draining buffered answers)
This should not block R18. It is outside this diff and was not introduced here. It needs a real server that sends the exit and then fully closes while credit writes are in flight. The result is only a wrong label, "connection lost" instead of an exit, and restarting is right either way. It is correctly queued as FR-6.

No new findings. The product change (`answered` flag, watcher check) is unchanged since the pass-1 review, and c5f2938 and 5d426e5 touch only a comment and tests.

## Rule check R18
| Rule | Result | Evidence |
|---|---|---|
| AC-R15 | pass | watcher still gives ConnectionLost for unanswered streams; the exit test is now deterministic |
| SEC-R19 / SEC-R29 | pass | no code path changed in these two commits |
| BASE-1 | pass | only 3 R18 files |
| BASE-3 | pass | red proof for pass 1 in 04_dev_R18.md; 30/30 runs after each test fix, as reported |
| BASE-50 | pass | reviewer changed nothing in either tree |

APPROVED
