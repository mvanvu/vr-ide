# Review R24: terminals and `/run` on server PTYs

Mode: code + security + design QA (banner and notices). Diff: `git -C .claude/worktrees/r24 show HEAD` (36914ee).
Tools used: Read, Bash (git show/grep/sed, one `cargo test -p vr-ide --lib remote_terminal` -> 20 passed, 0 failed), Skill, Write.

## Files read
- crates/vr-ide/src/commands/terminal.rs: read
- crates/vr-ide/src/commands/terminal/remote.rs: read
- crates/vr-ide/src/ui/terminal_view.rs: read
- crates/vr-ide/src/session.rs: read
- crates/vr-ide/src/i18n/en.toml, vi.toml: read
- crates/vr-ide/src/lib.rs: read
- crates/vr-ide/src/remote_terminal_tests.rs: read (helpers, start/close/drop tests)
- Followed contracts: vr-remote pty.rs `spawn_pty`/`pump_input`/`pump_output`/`RemotePty::drop`, remote.rs `live_session`/`pty_ticket`; vr-term `Terminal::drop`/`kill`; vr-ide place.rs `become_remote`/`place_allows`; commands/ssh.rs `reconnect`; ui/safe_text.rs `sanitize`.

## Findings

[minor] crates/vr-ide/src/i18n/en.toml:732 (vi.toml:728) — REAL-6: the "not connected" notice promises an automatic start that does not happen
Scenario: link down → Enter on a lost tab (or `terminal.new` / `/run`) → "not connected to bank: the terminal starts once the connection is back". After the reconnect nothing starts until the user presses Enter again or opens a new tab. Nothing is queued, so the user may wait for a terminal that only starts after another key press.
Fix: "not connected to {host}: press Enter again once the connection is back" (vi: "chưa kết nối tới {host}: nhấn Enter lại khi đã có kết nối"). The test only matches the "not connected" prefix, so it stays green.

[minor] crates/vr-ide/src/commands/terminal.rs:987 — a restart in a remote window sends a local tab's local folder to the server (depends on R28, uncertain)
Scenario: `become_remote` (place.rs:146) does not close the existing local tabs. The R24 code expects this, as the AC-R19 ssh-tab comment shows. Then Enter on an exited *local* shell tab → `restart` → `spawn_remote(dir = tab.cwd)`, where `tab.cwd` is a local path such as `/home/<local user>/proj`. That local path goes to the server as `PtyOpen` root, and the tab becomes remote. The comment says "never a local path". The impact is small: it leaks a local path name, and the result is "not found" or a shell in that server folder. Also `quit_allowed_for` (2026–2031) counts surviving local tabs as "remote terminals".
Fix: in `restart`, use `tab.cwd` only when `tab.remote`; otherwise use `remote_tab_dir(app)`. Count remote tabs (`t.is_remote() && t.running()`) for the remote wording. Or R28 ends local tabs on the switch; then note that here.

[minor] crates/vr-ide/src/commands/terminal/remote.rs:185-193 — stale resize after the hand-over
Scenario: `hand_over` takes the size S1, sets `inner` and unlocks. The UI then resizes to S2, which goes straight to `inner`. `hand_over` then calls `inner.resize(S1)`. The server PTY stays at S1 until the next resize, so the layout is wrong for that time. The window is only microseconds wide, at the end of a start.
Fix: keep the lock across the replay (`inner.resize` only queues a command on the link's channel), or re-read `st.size` after the replay.

[minor] crates/vr-ide/src/remote_terminal_tests.rs — no end-to-end test for close during the start
`Deferred` is unit-tested (refuses the hand-over), and reading the code confirms the chain: `hand_over` returns false → `run` returns → the only `Arc<RemotePty>` is dropped → `canceller.cancel()`. No test cuts the link, closes the tab, heals the link and asserts that no shell is left on the server.
Fix: add that test with `s.handle.cut()` and `close_tab`, then `heal`, then wait until the helper has no PTY / pid.

## Judged, no finding
- Place switch: every local start goes through `spawn_sized`: `spawn` → `spawn_program`, and the ssh path → `spawn_program_env`, both into `spawn_sized`. The AI path (ai/mod.rs:949) uses `spawn_sized` directly. In a remote window the `spawn` fallback to `/bin/sh` is refused too. new tab / `+` / toggle → `add_tab`. Session restore → `add_tab_in` (remote switch). `/run` → `type_line` → `add_tab`. Restart → `spawn_remote`. Ssh reconnect is refused twice (guard plus `spawn_sized`). There is no split command in terminal.rs.
- Lifecycle and deadlocks: `Deferred` never holds its lock while it calls into `inner`. The start thread holds no vr-ide lock. vr-remote's `live_session` and `pty_ticket` take the link lock only briefly. I found no path that waits on the supervisor or the fence. The live-session check happens again inside `spawn_pty`.
- Input-copy thread of an exited tab: it lives until the tab closes or restarts, together with vr-remote's `pump_input` and the old session's sender. That is two blocked threads per ended tab, freed by `replace_term`/`close_tab` (drop closes `in_w` → EOF → `send_end`). The `PtyTicket` count follows the Terminal, not this thread. Acceptable.
- The output copy keeps an `inner` clone, so after a close the cancel is delayed until EOF or EPIPE. vr-term's `kill` sends Hup and then Kill through `Deferred`, so the program still ends (the test proves it). Acceptable.
- Server text: the refusal reason is `sanitize`d (C0/C1/bidi visible) and cut to 200 chars. The shell name in the title fallback is sanitized. OSC 52 and title rules come from vr-term (test). Host sanitized.
- No `/proc` reads for server pids: `foreground_name` returns early, and session.rs skips remote tabs before `read_link /proc/<pid>/cwd`.
- Paste cap 256 KiB, checked after `encode_paste`. Residual FR-14 (several pastes just under the cap into a program that is not reading can fill the helper's 1 MiB queue): acceptable for now. It needs repeated large pastes into a stalled program, and the real fix (input credit) is in the protocol, as filed.
- R34: the added lines in terminal.rs, terminal_view.rs and session.rs contain no `std::fs`, `std::process`, `File::`, `Command` or `/proc` (only a doc comment). remote.rs has no `std::fs` or `File::`.
- i18n `[remote_term]`: 10 keys in en and in vi, the same names. Banner copy follows the existing `exit_*` three-width pattern on `theme.popup`, so Enter and the close key stay visible at 120/60/36 in both languages (test). The tab label is translated.

## Rule check R24
| Rule | Status | Evidence |
|---|---|---|
| AC-R9 | pass | add_tab/add_tab_in/type_line → spawn_remote; tests new_tab…, typing_paste_resize…, run_types…, close_ends… (ran: green) |
| AC-R15 | pass | ConnectionLost banner (terminal_view.rs:331-348), `not_connected` on Enter while down, restart in `tab.cwd`; drop_shows_connection_lost… test with real Supervisor. Copy issue filed as minor |
| AC-R19 | pass | terminal.rs:1431 guard plus `spawn_sized` refusal; ssh::reconnect has one caller |
| SEC-R8 | pass | place switch at the top of `spawn_sized`, all start paths traced; no local stat/proc for remote tabs; R34 grep clean. Local-folder-to-server edge filed as minor |
| SEC-R21 | pass | output_reaches_neither_the_clipboard_nor_the_window_title; reason, host and shell name sanitized; reason capped at 200 |
| REAL | fail (minor) | REAL-6: the `not_connected` copy promises an automatic start (finding 1); REAL-8 pass (refusal shows a reason) |
| EASE | pass | start off the UI thread (test < 1 s), Enter is the single action on an ended tab, oversized paste notice says what to do |

APPROVED

## Quick pass re-check
Scope: `git -C .claude/worktrees/r24 diff HEAD` (uncommitted on 36914ee). Files read: commands/terminal.rs, commands/terminal/remote.rs, i18n/en.toml, i18n/vi.toml, remote_terminal_tests.rs (all read). `cargo test -p vr-ide --lib remote_terminal` → 25 passed, 0 failed.

- Q1 fixed: `not_connected` now says "press Enter again once the connection is back" (en and vi). The drop test asserts the full prefix with the sanitized host.
- Q2 fixed: `restart` (terminal.rs:986-999) uses `t.cwd` only when `t.remote`, otherwise `remote_tab_dir`, and stores that server folder in `tab.cwd`. Quit wording (2031-2046): `remote` counts running remote tabs, and `local = running() - remote` uses the same `t.running()` predicate, so the subtraction cannot underflow. Local running tabs still get `terminal.quit_one/many`. Test: quit_question_counts_only_running_remote_tabs_as_remote ("1 remote … 1 terminal …").
- Q3 fixed, no deadlock: `hand_over` now holds `Deferred.st` while it calls `RemotePty::resize`. That call only takes vr-remote's `state.st` (`running()`) and `cmds` for a non-blocking `mpsc::send`; it never calls back into vr-term or `Deferred`. The UI thread's path is vr-term → `Deferred.st` → RemotePty internals, the same order. Nothing in vr-remote takes `Deferred.st` while holding its own locks. So there is no lock cycle; a UI resize only waits for one channel send. The new test checks the order (100x30 in/out before 120x40).
- Q4 fixed: a_tab_closed_while_starting_leaves_no_shell_on_the_server (cut → close → heal → second shell → only that pid left in the folder).
- Q5 (AC-R19 test) and Q6 (stty retry loop with deadline) read; both sound. The tests' `/proc` reads are test-only, against the local testkit server.

No new findings.

APPROVED

## Quick pass 2 re-check
Scope: `git -C .claude/worktrees/r24 diff HEAD` on ccdccf1, one test-only file: remote_terminal_tests.rs (read).

- `remote_terminal_a_start_the_server_refuses_shows_why_in_the_tab`: it still checks the status first (`wait_status`, Exited(END_UNKNOWN)), then calls `wait_text` with the same exact reason string. `wait_text` → `wait_screen` (terminal_tests.rs:120) polls until `WAIT` and then panics with the screen text, so the wait is bounded and the assertion is no weaker. The comment matches the code (remote.rs `run` writes the reason before `control.end`, and the emulator may draw it later). It fixes the race correctly. No product code changed.
- The terminal_tests flake the developer reports is outside R24's diff. It is not judged here.

No new findings.

APPROVED
