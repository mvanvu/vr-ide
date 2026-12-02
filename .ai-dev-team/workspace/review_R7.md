# Review R7 — vr-term: Terminal::attach, ConnectionLost, fence on spawn cwd

Mode: code + security. Scope: `git -C .claude/worktrees/agent-ae4319f6bad09c6cc show f7f63f7`.
Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-term/src/link.rs — read
- crates/vr-term/src/terminal.rs — read (diff, plus the full write / resize / kill / signal_group / Drop / read_loop / write_loop / wait paths)
- crates/vr-term/src/types.rs — read
- crates/vr-term/src/lib.rs — read
- crates/vr-term/tests/attach.rs — read (structure and assertions)
- crates/vr-term/tests/fence.rs — read
- crates/vr-term/tests/common/mod.rs — read (diff: `notify` helper)
- crates/vr-ide/src/ui/terminal_view.rs — read (2 arms)
- crates/vr-ide/src/ai/mod.rs — read (1 arm), followed callers in ui/ai_view.rs
- .ai-dev-team/capabilities.md — read
- Contract: crates/vr-core/src/fence.rs (check / check_resolved), 02_plan-remote.md "vr-term and vr-git seams", AC-R9, AC-R15, SEC-R8, D32.

## Findings

[low] crates/vr-term/src/terminal.rs:337 — CWE-59 spawn cwd fenced lexically, not as resolved
Data path: `SpawnOptions.cwd` → `fence::check` (lexical) → `is_dir()` / pty `chdir` (both follow symlinks).
Exploit: needs a symlink inside one of vr-ide's own allowed dirs (config/state/cache) that points outside them; a cwd through it passes the fence and the local shell starts in the target. The fence module doc says entry points that reach the disk use `check_resolved` (D59); vr-search/vr-fs/vr-core do, vr-git `cmd.rs` uses `check` too. The server cannot create such a link locally, so this is not reachable from the remote side.
Impact: a local shell in a remote window could start outside the allowed set; no server-controlled path.
Fix: `vr_core::fence::check_resolved(&opts.cwd).map_err(TermError::Fenced)?;` and one fence.rs test with a symlink under `allowed` pointing at the decoy.

[minor] crates/vr-term/src/terminal.rs:732 / src/link.rs:31 — `PtyControl::signal` runs while the status lock is held
Scenario: a later `PtyControl` (R18/R24) whose `signal` blocks on the transport (full channel, slow ssh) keeps `shared.status` locked; `status()`, `write()`, `snapshot()` and the reader's marker check on the UI thread wait behind it, and `link_wait_loop` cannot record `ConnectionLost` until it returns. The lock is only needed for the local pid-recycle guarantee.
Fix: either document on the trait that `signal` / `foreground` must not block (they run under the terminal's locks and on the UI thread), or for the control branch read the status, drop the guard, then call `control.signal`.

[minor] crates/vr-ide/src/ai/mod.rs:1957 — `ConnectionLost` maps to `None`, which every caller reads as "running"
Scenario: an AI tab whose link drops shows no ended line (`ai_view.rs:114` returns no lines), no warning tab style (`:470`, `:751`) and no state (`:726`). Not reachable at this commit (no caller of `Terminal::attach` in vr-ide); in scope of R25 (AC-R15 for AI). Handoff note for the leader, not a defect of R7.
Fix: R25 replaces `exit_code` with a status that distinguishes ConnectionLost.

## Rule check R7
| Rule | Result | Evidence |
|---|---|---|
| AC-R9 | pass | vr-term part: output/input/emulator replies over the pipes (attach.rs `attach_shows_output_and_sends_input_and_emulator_replies`), resize with whole-window px to the control (terminal.rs:625-631, test `attach_resize_goes_to_the_control_with_whole_window_pixels`), Drop = Hup → Kill after KILL_GRACE → pipes closed (Drop + `kill`, tests `attach_drop_*` assert signal order and BrokenPipe). Server side is other tasks. |
| AC-R15 | pass | vr-term part per D32: `link_wait_loop` records `ConnectionLost` and notifies; `write` refuses (status != Running), `signal_group` refuses, `resize` skips the control when not Running; screen kept (`attach_connection_lost_keeps_the_screen_and_refuses_input_and_signals`). Tab bar / status texts terminal_view.rs:163, :399. Enter/"not connected"/restart are R24/R25. |
| SEC-R8 | pass | fence check is the first disk-touching step of `spawn_with` (terminal.rs:337, before `is_dir`), error carries only `fence::VIOLATION` (no path); fence.rs: decoy, missing, relative, `.`, `..`, trap mode, allowed dir runs, attach in trap mode; red proof in notes (3 FAILED without the line). Lexical-only gap filed as [low] above. |
| BASE-1 | pass | diff = vr-term files on the board row + 3 approved vr-ide arms + capabilities line + tests/common helper |
| BASE-2 | pass | `PtyControl`, `PtyLink`, `AttachOptions`, `Terminal::attach` signatures match the plan seam exactly |
| BASE-3 | pass | red proof for fence recorded with cp/cmp; attach red noted before code |
| BASE-4 | pass | command outputs in notes (13/5 passed, vr-term all, vr-ide filters, guard) |
| BASE-6 | pass | English, why-comments |
| BASE-9 | pass | cwd validated before use; `TermError::Fenced` displays only the constant message |
| BASE-16 | pass | reuses `vr_core::fence::check`, shares `Parts`/`start_io`/`read_loop`/`write_loop` with `spawn_with` (no copy) |
| BASE-24 | pass | commit made by leader; notes say no git add/commit |
| BASE-25 | pass | guard run as written (`cargo fmt --all --check`, workspace clippy) per notes |
| BASE-51 | pass | `cmp` identical recorded after red-proof restore |

APPROVED

## Re-review R7 — quick pass 1
Scope: `git -C .claude/worktrees/agent-ae4319f6bad09c6cc diff` (uncommitted on top of f7f63f7 + master merge).

### Files read
- crates/vr-term/src/terminal.rs — read
- crates/vr-term/src/link.rs — read
- crates/vr-term/tests/fence.rs — read
- .ai-dev-team/workspace/04_dev_R7.md `## Quick pass 1` — read

### Earlier findings
- [low] terminal.rs:337 lexical fence: fixed. `spawn_with` now calls `fence::check_resolved` before `is_dir`. The new test `a_cwd_symlinked_out_of_the_fence_is_refused_and_nothing_runs` sets up `allowed/link -> decoy`, then checks that both `link` and `link/sub` are refused and that no `ran-here` file appears in the decoy folder. The notes record a red run first.
- [minor] signal_group under the status lock: fixed. In the control branch, `status` is dropped before `control.signal`, and the trait doc now says the call runs without a terminal lock and on the caller's thread.
- [minor] ai/mod.rs ConnectionLost → None: left for R25, as agreed.

### Race check of the lock change
The status lock only matters for the local path, where it keeps the pid from being reused before the process group is signalled. That path still runs under the lock and has not changed. For an attached terminal, the program can now end between the `Running` read and `control.signal`. That case is covered:
- The signal goes to the control, not to a local pid. By the trait's contract, the control answers `false` once the program has exited. Reaping and pid reuse on the server side belong to the side that owns the PTY.
- `kill()` copes with either answer. On `true` it falls through to `wait_exit`, which returns as soon as the waiter has recorded the end.
- `Drop` sets `waiter_stop` only after `kill()` returns, so the order is the same as before.
- No terminal lock is held across the call, so a slow control can no longer block the waiter from recording `ConnectionLost`.
- No other file and no other line changed.

New findings: none.

| Rule | Result | Evidence |
|---|---|---|
| SEC-R8 | pass | terminal.rs:337 `check_resolved`; fence.rs symlink decoy test (red, then green, per notes; fence 6 passed) |
| AC-R9 / AC-R15 | pass | unchanged apart from when the status lock is released; the signal order is still asserted by the attach tests (notes: attach ok) |

APPROVED
