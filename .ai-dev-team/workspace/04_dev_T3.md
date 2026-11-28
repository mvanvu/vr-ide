# T3 Bug: ctrl+c ending an agent leaves a blank AI tab
- Worktree: /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a263ea03c5eb97684 (branch worktree-agent-a263ea03c5eb97684, base b90dac5 = HEAD; nothing staged or committed)
- Skills called: ai-dev-team:implementation (bug procedure)
- Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, Agent (not used), Artifact (not used), SubagentHandback

## Progress
- read: ai_view.rs, ai/mod.rs (fit/refresh/snapshot), commands/terminal.rs TermTab, vr-term terminal.rs/snapshot.rs/types.rs; alacritty_terminal 0.26 `Term::swap_alt` (the inactive grid is private)
- repro (raw): `qa-artifacts/T3/record_claude.py` on real claude 2.1.332 (default account, no prompt sent) -> `qa-artifacts/T3/claude.raw`: claude enters `ESC[?1049h`, draws everything on the alternate screen, and on the 2nd ctrl+c sends `ESC[?1049l` and exits without printing anything on the main screen
- repro (app, before): `tui_drive.py` on the installed build `~/.cargo/bin/vr-ide --tui` 120x40 -> `qa-artifacts/T3/before/running.txt` (claude UI) / `before/exited.txt` (AI tab empty above `[exited 0] enter: start again (claude --continue)`)
- red: `crates/vr-term/tests/alt_exit.rs` 3 of 4 fail before the fix (screen = empty main screen / old main history); `ai_tests::ctrl_c_ending_an_alternate_screen_agent_keeps_its_screen` red by mutation (snapshot compose disabled, from a copy `qa-artifacts/T3/terminal.rs.orig`, restored with cp, `cmp` identical): `qa-artifacts/T3/red-ai.txt`: timed out, 23 blank rows
- code: `crates/vr-term/src/alt.rs` (new), `crates/vr-term/src/terminal.rs`, `crates/vr-term/src/lib.rs`
- flake found and fixed: the copy was stored after the emulator lock was released, so a snapshot could see the main screen without the copy (1 of 3 runs); now stored under the lock (15/15 runs green)
- related tests, lint, guard: green (below)
- repro (app, after): `target/debug/vr-ide --tui` 120x40, same steps -> `qa-artifacts/T3/after/exited.txt`

## Root cause
Full-screen agents (claude 2.1, codex) draw only on the alternate screen and leave it (`ESC[?1049l`) as they exit. The emulator then shows the main screen. For an agent started in its own fresh PTY that screen is empty, and `Terminal::snapshot` (the only source of what the AI tab, and a terminal tab, draws) has nothing else to show: the alacritty alternate grid is private and is not kept anywhere. So the exited view is blank above the exited line and scrolling back finds nothing. The cause is not in ai_view / ai/*: the exited-line logic is right, but the cells it gets are empty.

## Fix
- The reader (`Feed` in terminal.rs) looks for a private mode reset naming 1049/1047/47 (`alt::find_leave`, which holds an unfinished `ESC[?..` tail until the next read and flushes it at EOF). Just before parsing that reset, while the alternate screen is active, it copies the screen and stores it with the main-screen cursor line after leaving (`Shared.alt_left`), under the emulator lock.
- `Terminal::write` drops the copy (input after leaving means the program went on in the main screen, e.g. a shell after vim, or ssh after a remote vim).
- `Terminal::snapshot` of an exited program, at the bottom of its view and not on the alternate screen, returns `alt::compose`: the kept screen's rows with text (losing top rows when they no longer fit, e.g. because of the exited line's reserved row), then the main-screen rows written after leaving (codex's "To continue this session…" lines), with the cursor hidden. A scrolled-back view shows the real history; Enter restarts as before (a new Terminal starts with no copy).
- The bottom terminal panel uses the same path: a terminal tab whose program exits right after leaving the alternate screen (a TUI run directly) keeps its last screen above `[process exited N]` too. A shell that ran vim and was then typed into is unchanged (the input drops the copy).
- Both frontends: the window (`window_frontend.rs` -> `event_loop::step` -> `draw_frame(ui::render)`) and `--tui` draw through the same `ui::render` and `Terminal::snapshot`.

## Files changed
- crates/vr-term/src/alt.rs (new: find_leave, Left, compose + 6 unit tests)
- crates/vr-term/src/terminal.rs (Feed reader wrapper, Shared.alt_left, write drops it, snapshot composes)
- crates/vr-term/src/lib.rs (mod alt)
- crates/vr-term/tests/alt_exit.rs (new: 4 PTY tests, sizes 80x24/120x40/40x12 + shrink after exit)
- crates/vr-ide/src/ai_tests.rs (ALT_AGENT stand-in + `ctrl_c_ending_an_alternate_screen_agent_keeps_its_screen`: open, ctrl+c through App::handle_key, draw the full UI at 80x24/120x40/40x12, agent text above the `[exited 0]` line; Enter restarts)

## Repro before / after (BASE-37, --tui, real claude 2.1.332, default account, no prompt; steps f12, enter, enter, wait, ctrl+c ctrl+c)
Before (installed build, before/exited.txt, AI panel column):
```
│ 1 claude x                                  +
│
│            (rows 3..37 empty)
│[exited 0] enter: start again (claude
│--continue)
```
After (fixed build, after/exited.txt):
```
│ 1 claude x                                  +
│▝▜██████▀  Opus 5.5 · Claude Team
│ ▝▝   ▝▝   ~/…/qa-artifacts/T3/claude-dir
│ ...
│───────────────────────────────────────────────
│❯ Try "how do I log an error?"
│───────────────────────────────────────────────
│  ⚠ Transcript saving is off — inherited CLA…
│  Opus 5.5
│  Press Ctrl-C again to exit
│[exited 0] enter: start again (claude
│--continue)
```
Enter then restarted claude with its continue arguments (after/restarted.txt). Here claude answered "No conversation found with session ID" and exited 1, because no prompt was sent and transcript saving is off in this agent environment (inherited CLAUDE_CODE_CHILD_SESSION). Its output is shown and the tab is not blank. Stand-in: `qa-artifacts/T3/alt-agent.sh` (same exit behaviour as claude; the tests embed the same script).
- Window (default frontend): BLOCKED-STEP: replaying keys in the native window — no input-injection tool is installed (no xdotool/ydotool/wtype; BASE-17 forbids installing one). Next route taken: the window renders through the same `event_loop::step` -> `ui::render` -> `Terminal::snapshot` path that the `--tui` replay and `ai_tests::ctrl_c_ending_an_alternate_screen_agent_keeps_its_screen` (TestBackend, full `ui::render`) cover. qc can replay it by hand in the window.

## Commands run + result (trimmed)
- `run-heavy.sh cargo test -p vr-term` (the crate is small; terminal.rs is shared by every vr-term test): lib 29 passed; alt_exit 4 passed; attention 3; env 1; flood 1 (+1 ignored); leak 1; marker 6; pty 22 passed (`qa-artifacts/T3/green.txt`)
- `cargo test -p vr-ide --lib ai_tests::`: 45 passed, 2 failed (`claude_gets_browser_env`, `an_unusable_vr_ide_path_gives_no_browser_and_one_notice`). Not mine: this shell inherits `BROWSER=<state>/ai-login/bin/vr-ide-login.claude.<account>` from the vr-ide that runs the agent. With `env -u BROWSER`: 47 passed, 0 failed
- `cargo test -p vr-ide --lib terminal_tests::`: 57 passed; `--lib ui::`: 100 passed (2 ignored)
- final re-run after fmt: alt_exit 4 passed; alt:: 6 passed; ai_tests:: (env -u BROWSER) 47 passed
- `cargo clippy -p vr-term --all-targets -- -D warnings`: Finished, no warnings
- `cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings`: Finished, no warnings
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` (via run-heavy.sh): rc=0, `Finished dev profile` (`qa-artifacts/T3/guard.txt`)
- rustfmt was run only on the 4 changed/new .rs files

## Deviations from the plan
- None. The fix is in vr-term (allowed by the brief: the cause is the emulator's alternate-screen handling); none of T1's files touched.

## Out-of-scope issues noticed
- Restarting a claude session that never got a prompt passes the continue/resume arguments for a conversation claude did not save -> "No conversation found", exit 1 (seen here with transcript saving off; it may also happen to a user who quits before the first prompt). Not changed.
- The `ai_tests` browser-env tests depend on the caller's `BROWSER`; they fail when run from inside vr-ide's own agent terminal.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| grid copy of the emulator screen | vr-term snapshot.rs | reused `snapshot::capture` + `Capture::into_grid` |
| held-tail byte scanning across reads | vr-term marker.rs (MarkerScan) | same idea but a different matcher (variable params) -> small `alt::find_leave` |
| PTY test helpers | capabilities.md, crates/vr-term/tests/common | reused `spawn`, `spawn_opts`, `opts`, `wait_for`, `find_row`, `has_text`, `screen` |
| AI panel test harness | ai_tests.rs | reused `ai_app`, `script`, `tool`, `wait_for`, `wait_exit`, `terminal_tests::{draw,row_text}` |
| pty screen model for TUI replay | capabilities.md T10 `vt.py` | file no longer in qa-artifacts -> wrote `qa-artifacts/T3/tui_drive.py`, added to capabilities.md |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-6 | pass | `ai_tests::ctrl_c_ending_an_alternate_screen_agent_keeps_its_screen` (80x24, 120x40, 40x12, Enter restarts); `vr-term/tests/alt_exit.rs` (4 tests incl. scroll back + shrink after exit); --tui replay with real claude before/after in `qa-artifacts/T3/{before,after}/exited.txt`; window: same render path (BLOCKED-STEP above) |
| BASE-1 | pass | diff: crates/vr-term/{src/alt.rs,src/terminal.rs,src/lib.rs,tests/alt_exit.rs}, crates/vr-ide/src/ai_tests.rs; out-of-scope items only in the notes |
| BASE-2 | pass | public vr-term API unchanged (`snapshot()`, `write()` signatures the same; `alt` is `pub(crate)`) |
| BASE-3 | pass | alt_exit 3/4 red before the fix; ai test red by mutation (`qa-artifacts/T3/red-ai.txt`) |
| BASE-4 | pass | trimmed outputs above, `qa-artifacts/T3/{green,guard}.txt` |
| BASE-5 | pass | tests/builds/clippy/guard via `run-heavy.sh`; single-file reruns direct |
| BASE-6 | pass | English; comments explain why (alt.rs module doc, terminal.rs lock comment); no bug history |
| BASE-10 | pass | only vr-term tests + vr-ide `ai_tests::`, `terminal_tests::`, `ui::`; two env failures reported as not mine |
| BASE-11 | pass | no stash/checkout/restore/reset run |
| BASE-14 | pass | the one long run (vr-ide test build) ran as a background task and the turn ended |
| BASE-15 | pass | stopped nothing; replay scripts kill only the child they forked; `ps` shows no claude/vr-ide of mine left |
| BASE-16 | pass | `## Reuse` table; capabilities.md lines added for alt.rs and tui_drive.py |
| BASE-17 | pass | no tool installed (window key replay recorded as BLOCKED-STEP instead) |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | notes created at the start, progress lines per step |
| BASE-22 | pass | new test file/fns follow their neighbours (`tests/alt_exit.rs` like `tests/marker.rs`; `ALT_AGENT` like `ECHO_AGENT`) |
| BASE-23 | pass | entry paths: ctrl+c via App::handle_key (ai test), raw PTY write (vr-term tests), Enter restart in the ai test |
| BASE-24 | pass | no git add/commit/reset |
| BASE-25 | pass | guard run exactly as written, rc=0 |
| BASE-34 | pass | BLOCKED-STEP for the window key replay, with the next route recorded |
| BASE-35 | pass | USER-4: no other app/system setting touched; USER-5: no key added (ctrl+c already goes to the agent, Enter restart unchanged) |
| BASE-37 | pass | before/after replay of the user's steps with real claude in --tui, installed build vs fixed build |
| BASE-38 | pass | rustfmt only on the 4 changed .rs files |
| BASE-46 | pass | after-replay ran on `target/debug/vr-ide` built from the final code (only rustfmt layout changes after it; guard green) |
| BASE-49 | pass | claude/vr-ide usage taken from the README/code (picker keys, f12); no `--help` probing |
| BASE-51 | pass | mutation from `qa-artifacts/T3/terminal.rs.orig`, restored with cp, `cmp` identical |
| COST-1 | pass | as BASE-5 |
| COST-3 | pass | no sleep loops in the shell; replay waits are select() timeouts inside the driver |
| COST-4 | pass | no full-suite run |
| COST-5 | pass | replays terminate the vr-ide they started (SIGTERM, waitpid); claude exits on ctrl+c |
| COST-8 | pass | batched reads/edits; no python heredoc edits of project files |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set: all vr-term tests (terminal.rs is shared), plus the users of the snapshot/AI view -> ai_tests, terminal_tests, ui:: |
| COST-13 | pass | scripts in `qa-artifacts/T3/` only |
| COST-16 | pass | long outputs written to `qa-artifacts/T3/*.txt`, trimmed in context |

n-a: BASE-7 (no commit asked) · BASE-8 (no dependency change) · BASE-9 (no input boundary, query or auth path; the parser only reads PTY bytes, with a bounded scan of 32 param bytes) · BASE-12, BASE-13, BASE-31 (nothing written outside the repo/team folder, no untracked file deleted, no container) · BASE-20 (nothing removed) · BASE-21 (no secrets in the output; claude.raw holds only UI text) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-44 (no shared data, demo or fake adapter) · BASE-28 (no third-party code changed) · BASE-29, BASE-40, BASE-41 (no browser session, outward write or credential) · BASE-32 (the brief lists no decisions for this area) · BASE-33 (no other system state relied on) · BASE-36 (within the app's terminal/AI scope) · BASE-39 (no schema) · BASE-42 (no test settings changed) · BASE-43 (no access rule) · BASE-45 (AC-6 text from the brief; spec untouched, README/docs not edited per the brief) · BASE-47 (no computed value shown elsewhere) · BASE-48 (no machine state reported beyond process exit) · BASE-50 (developer, not verifier) · COST-2, COST-6, COST-7, COST-11, COST-12, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21 (no web UI sweep/browser, no audits, no e2e, leader/qc-only rules, no CI wait, no goldens regenerated)
## Round 1 progress
- read review_T3.md (finding 1 major: input in the leave-to-reap gap drops the copy; finding 2 minor: full history)
- red: 2 new alt_exit tests fail on the round-0 code (`qa-artifacts/T3/red-round1.txt`): `keys_sent_while_the_program_exits_keep_its_screen` timed out on an empty screen; `a_full_history_still_shows_what_came_after_leaving` showed `AGENT SCREEN / > prompt line / after` with `bye` missing
- code: alt.rs (`EXIT_GRACE`, `Left::{history, at, input}`, `Left::holds`), terminal.rs (write only marks input; `Shared.{scrollback, exited_at}`; snapshot filters by `holds`; wait_loop records the exit time)
- green: related tests, clippy, guard, replay with the real claude on the rebuilt binary

## Round 1
Review: `review_T3.md` (CHANGES_REQUESTED). Per finding:

1. [major] Input in the leave-to-reap gap drops the copy: **fixed**. Unlike the reviewer's suggestion, the copy is not dropped on output after input. The reason: once claude has exited its tty is back in cooked mode with echo, so a third ctrl+c is echoed as `^C`. That is output after input, and "drop on output after input" would blank the tab again. The replay below shows that `^C` echo. The rule chosen:
   - `Terminal::write` only marks the copy (`Left.input = true`).
   - The copy holds unless keys were sent after leaving **and** the program exited more than `alt::EXIT_GRACE` (1 s) after leaving.
   - The waiter records the exit time (`Shared.exited_at`, when `waitid` sees the exit, before the reap).
   - An exiting agent gets its stray keys within its cleanup time, so the screen survives. vim in a shell: the shell exits long after vim left, after keys were typed, so the copy is dropped.
   - Test (red first, then green): `keys_sent_while_the_program_exits_keep_its_screen`. The stand-in leaves `ESC[?1049l`, turns echo back on, ignores INT, sleeps 0.5 s, then exits 0. Two ctrl+c are sent after `!alt_screen` while `status()` is still Running, and the screen must still show. `input_after_leaving_shows_the_main_screen` now types 1.2 s after leaving (past the grace). Unit test `holds_unless_keys_reached_a_program_that_went_on_or_the_history_lost_count`.
2. [minor] Full history: **fixed** by dropping the copy whenever the line count is no longer exact (reviewer's second option). `Left::holds` needs `scrollback_len < cap` (lines scrolled out at the cap leave the length unchanged) and `scrollback_len >= Left.history` (history cleared since leaving). With a cap of 0 nothing ever drops out of the history, so the copy is kept; only output that scrolls the screen after leaving would be missed there. Test (red first, then green): `a_full_history_still_shows_what_came_after_leaving` (scrollback 5, 40 lines before, `bye` / `after` printed after leaving): `bye` sits directly above `after`. Before the fix `bye` was lost under the kept screen. Long-lived bottom-panel tabs with a full history now show their plain main screen.

### New states (round 1)
- `Left.input`. Quit / Drop: freed with the Terminal. A second leave: replaced by a fresh copy with `input = false`. Keys after exit: `write` returns `Closed` first and marks nothing.
- `Shared.exited_at`: set once by the waiter. If the reap never comes, it is never set and no compose happens, as before.
- A hung exit (keys sent, the program takes longer than 1 s): the copy is dropped and the plain main screen shows, which is what a terminal shows. Nothing is lost or stuck.

### Round 1 commands (trimmed)
- `cargo test -p vr-term --lib`: 30 passed (alt:: 7)
- `cargo test -p vr-term --test alt_exit`: 6 passed, 5 runs in a row
- `env -u BROWSER run-heavy.sh cargo test -p vr-ide --lib ai_tests::`: 47 passed (`qa-artifacts/T3/round1-ai.txt`)
- `cargo clippy -p vr-term --all-targets -- -D warnings`: rc=0; `cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings`: rc=0
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy.sh: rc=0 (`qa-artifacts/T3/guard-round1.txt`)
- rustfmt only on alt.rs, terminal.rs, tests/alt_exit.rs
- Replay (BASE-37/46): rebuilt `target/debug/vr-ide --tui` 120x40, real claude, then f12, enter, enter, ctrl+c x3 in one burst, then a 4th ctrl+c 50 ms later. Result in `qa-artifacts/T3/after-round1/exited.txt`: claude's last screen (its banner; with a burst claude erases its prompt area itself before leaving), the echoed `^C` below it, and `[exited 0] enter: start again (claude --continue)`. The tab is not blank.

### Rule compliance rows changed in round 1
| Rule | Status | Evidence |
|---|---|---|
| AC-6 | pass | adds `keys_sent_while_the_program_exits_keep_its_screen` and the burst replay `after-round1/exited.txt`; all earlier evidence still green |
| BASE-3 | pass | both round-1 tests red before the change (`red-round1.txt`) |
| BASE-10 | pass | only vr-term lib + alt_exit + vr-ide `ai_tests::` |
| BASE-25 | pass | guard rc=0 (`guard-round1.txt`) |
| BASE-46 | pass | replay ran on the binary built from the round-1 code |
| BASE-51 | n-a | no experiment in round 1 (tests red on the unchanged round-0 code) |

DONE
## Round 2 progress
- read review_T3.md Re-check round 1 (open: pgrp instead of time, vim;exit stale screen, cols change)
- red: 3 new alt_exit tests fail on the round-1 code (`qa-artifacts/T3/red-round2.txt`): `a_slow_exit_after_keys_keeps_the_screen` (screen `^C^C` only), `a_shell_exiting_right_after_its_child_left_shows_the_main_screen` (VIM SCREEN shown), `a_width_change_after_the_exit_keeps_the_view_in_order` (re-wrapped `000…` rows pulled in at 40 cols)
- code: process-group rule (sampled when the alternate screen is entered), frozen view on a width change, time grace removed
- flake seen and fixed: sampling `tcgetpgrp` at the leave failed 1 of 10 runs (the shell had already taken the terminal back). Sampling at the enter is race-free: 20 of 20 runs green
- green: related tests, clippy, guard, replay with the real claude on the rebuilt binary

## Round 2
Review: `review_T3.md` `## Re-check round 1`. Per finding:

1. [major, uncertain] A slow exit after keys dropped the copy: **fixed with the process-group route**. `EXIT_GRACE`, `Left.at` and `Shared.exited_at` are removed.
   - The reader records whether the child's own process group held the PTY. It reads `rustix::termios::tcgetpgrp` on the reader's master copy, the same source as `foreground_pgid()`. Cargo: the `termios` feature was added to vr-term's existing rustix dependency; this is not a new dependency.
   - The sample is taken when the alternate screen is **entered** (`ESC[?1049/1047/47h`, `alt::find_switch` now reports set and reset). The leave falls back to a sample at leave time only if no enter was seen.
   - Why at enter: a job-control shell hands the terminal to a program before exec, so whoever enters holds the terminal. At the leave, vim may already have exited and the shell taken the terminal back. Sampling at the leave failed 1 of 10 runs of the shell test.
   - `Left.root`: the terminal's own program left the screen (an agent in the AI panel, a TUI run directly in a tab). Keys never drop the copy, however long the shutdown takes.
   - `!root` (vim in a job-control shell): the first key drops it (`holds` returns false).
   - Test: `a_slow_exit_after_keys_keeps_the_screen`. The stand-in leaves, turns echo on, ignores INT and takes 2 s to exit. ctrl+c is sent right after leaving and again 1.2 s later; the screen is kept.
2. [minor] Stale vim screen when the shell exits right after vim: **fixed** by the same rule. Test `a_shell_exiting_right_after_its_child_left_shows_the_main_screen`: `set -m` shell, a child enters and leaves the alternate screen, `exit` is typed at once, and the main screen shows.
   - The round-1 test `input_after_leaving_shows_the_main_screen` modelled "the terminal's own program leaves, then gets keys". The new rule keeps the screen there by design, so the test became `a_shell_going_on_after_its_child_left_shows_the_main_screen`: a `set -m` shell, its child leaves, the shell runs another command, then exits, and the main screen shows.
3. [minor] Width not checked: **fixed**.
   - `Left.cols` is recorded at the leave; `holds` needs `main.cols == cols`.
   - `Terminal::resize_with_pixels` calls `keep_left_across_width` before the emulator re-wraps. For an exited program at the bottom of its view whose copy holds, it fixes the view as it is now (`Left.frozen = alt::content(..)`). Otherwise, including a still-running program, the copy is dropped.
   - `compose` fits a fixed view to any later size: bottom rows kept, rows cut or padded.
   - Test `a_width_change_after_the_exit_keeps_the_view_in_order`: a 150-char line wraps before the agent runs; after the exit the width goes to 40, then 120. Both show exactly `AGENT SCREEN / > prompt line / bye / after`.
   - Unit tests: `holds_unless_keys_reached_a_program_that_went_on_or_the_history_lost_count` (root/input/width/frozen cases) and `a_fixed_view_is_cut_or_padded_to_the_size`.

### New states (round 2)
- `Left.root`, sampled at the enter. If `tcgetpgrp` fails or there is no pid, it is false: keys then drop the copy, the conservative side. If the terminal's own program runs a child that enters the alternate screen without job control, the child is in the root's group, so root is true; that is the agent case. Each enter resamples.
- `Left.frozen`, set once per copy, on the first width change after the exit. Freed with the copy or the Terminal. Output parsed after the exit but before that width change is in it. Output the reader still parses after the freeze is not, which needs a resize in the same instant as the exit.
- Width change while running: the copy is dropped (that program may still print after leaving). Height changes keep it (alacritty keeps the absolute line when it grows or shrinks rows).
- Lock order unchanged: emulator, then `alt_left` (in the leave and the resize). `alt_left` alone in `write`, and after the emulator is released in `snapshot`.

### Round 2 commands (trimmed)
- `cargo test -p vr-term --lib`: 31 passed (alt:: 8)
- `cargo test -p vr-term --test alt_exit`: 9 passed, 20 runs in a row
- `env -u BROWSER run-heavy.sh cargo test -p vr-ide --lib ai_tests::`: 47 passed (`qa-artifacts/T3/round2-ai.txt`)
- `cargo clippy -p vr-term --all-targets -- -D warnings`: rc=0; `cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings`: rc=0
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy.sh: rc=0 (`qa-artifacts/T3/guard-round2.txt`)
- rustfmt only on alt.rs, terminal.rs, tests/alt_exit.rs
- Replay (BASE-37/46): rebuilt `target/debug/vr-ide --tui` 120x40, real claude, burst of 3 ctrl+c, then a 4th. `qa-artifacts/T3/after-round2/exited.txt`: claude's last screen, the echoed `^C` and `[exited 0] enter: start again (claude --continue)`. Not blank.

### Rule compliance rows changed in round 2
| Rule | Status | Evidence |
|---|---|---|
| AC-6 | pass | adds `a_slow_exit_after_keys_keeps_the_screen`, `a_width_change_after_the_exit_keeps_the_view_in_order`, replay `after-round2/exited.txt`; earlier evidence still green |
| BASE-3 | pass | the 3 round-2 tests red on the round-1 code (`red-round2.txt`) |
| BASE-8 | pass | no new dependency; the `termios` feature was added to the existing rustix (needed for `tcgetpgrp` on the reader's fd; portable-pty's handle is not shared with the reader) |
| BASE-10 | pass | only vr-term lib + alt_exit + vr-ide `ai_tests::` |
| BASE-20 | pass | removed test `input_after_leaving_shows_the_main_screen` (rewritten as the job-control variant); `grep -rn input_after_leaving` finds no other reference |
| BASE-25 | pass | guard rc=0 (`guard-round2.txt`) |
| BASE-46 | pass | replay ran on the binary built from the round-2 code |
| BASE-51 | n-a | no experiment this round |

DONE
## Round 3 progress
- read review_T3.md Re-check round 2 (ssh tab: root program hosts remote programs)
- red: `a_host_program_going_on_after_a_leave_shows_the_main_screen` fails on the round-2 code (`qa-artifacts/T3/red-round3.txt`): with hosts_programs on, the exited view still shows `REMOTE VIM` above `remote$ LS ls / logout`
- code: `SpawnExtras.hosts_programs`; ssh.rs sets it; the reader treats a host as never the program that left
- test race fixed: the stand-in turned echo off after drawing, so an early ctrl+c was echoed as `^C` onto its screen (width test, 3 of 25). `stty -echo` now comes first: 25 of 25 green
- green: related tests, clippy, guard, replay with the real claude on the rebuilt binary

## Round 3
Review: `review_T3.md` `## Re-check round 2`. Finding:

[major] An ssh tab (and docker exec -it, mosh, kubectl exec -it run directly) counts every remote program as the root: **fixed** as the reviewer suggested, with a spawn flag.
- New `vr_term::SpawnExtras::hosts_programs: bool`, default false. Doc: the program hosts programs of its own that share its process group here, so one of those leaving the alternate screen is not the program quitting.
- In `Terminal::spawn_with`, a host gets `root = None` in the reader (`read_loop(.., scan, root)`), so `root_in_foreground()` is always false. Every leave it shows behaves like vim in a local shell: the first key afterwards drops the copy.
- `crates/vr-ide/src/commands/ssh.rs` sets `hosts_programs: true` (the one line in scope this round). AI sessions (`ai/mod.rs`, explicitly false) and local terminal tabs (`SpawnExtras::default()`) keep the screen. Every `SpawnExtras` literal was updated: ssh.rs, ai/mod.rs, vr-term tests/marker.rs ×3; the others use `..Default::default()`. The Debug impl shows the flag.
- Programs run directly in a local tab (no `hosts_programs`) keep the round-2 behaviour. A user who sets a local tab's program to `ssh` or `docker exec` gets the stale-screen case. Local tabs start the user's shell, so a typed `ssh` runs under job control and is not root.
- Test (red first, then green): `a_host_program_going_on_after_a_leave_shows_the_main_screen`. The root program draws `REMOTE VIM` on the alternate screen, reads `:q`, leaves, prints a prompt, runs `ls`, prints `logout` and exits.
  - With `hosts_programs` on, the main screen shows with no `REMOTE VIM`.
  - With it off, the screen is kept (the agent / local-TUI case).
  - This also restores coverage of "the root program goes on in the main screen after keys".

### New states (round 3)
- `hosts_programs` is fixed at spawn; there is no runtime state. An ssh reconnect (Enter) spawns again through ssh.rs with the flag on.

### Round 3 commands (trimmed)
- `cargo test -p vr-term --lib`: 31 passed; `--test alt_exit`: 10 passed, 25 runs in a row; `--test marker`: 6 passed
- `env -u BROWSER run-heavy.sh cargo test -p vr-ide --lib ai_tests::`: 47 passed; `ssh_tests::`: 53 passed; `terminal_tests::`: 57 passed (`qa-artifacts/T3/round3-ide.txt`)
- `cargo clippy -p vr-term --all-targets -- -D warnings`: rc=0; `cargo clippy -p vr-ide --all-targets --no-default-features -- -D warnings`: rc=0
- guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy.sh: rc=0 (`qa-artifacts/T3/guard-round3.txt`)
- rustfmt only on the changed files (vr-term terminal.rs, types.rs, tests/alt_exit.rs, tests/marker.rs; vr-ide commands/ssh.rs, ai/mod.rs)
- Replay (BASE-37/46): rebuilt `target/debug/vr-ide --tui`, real claude, burst of ctrl+c. `qa-artifacts/T3/after-round3/exited.txt`: claude's last screen, the echoed `^C` and `[exited 0] enter: start again (claude --continue)`. Not blank.

### Rule compliance rows changed in round 3
| Rule | Status | Evidence |
|---|---|---|
| AC-6 | pass | AI sessions keep the screen (ai_tests, replay `after-round3/exited.txt`); ssh tabs drop it after keys (`a_host_program_going_on_after_a_leave_shows_the_main_screen`) |
| BASE-1 | pass | the round's vr-ide edits are the one-line flag in commands/ssh.rs (allowed by the leader) and the explicit `false` in ai/mod.rs (T3 scope) |
| BASE-2 | pass | `SpawnExtras` gains a field with a `Default` of false; every literal was updated, behaviour for existing callers unchanged |
| BASE-3 | pass | red on the round-2 code (`red-round3.txt`) |
| BASE-10 | pass | vr-term lib + alt_exit + marker (literal changed) + vr-ide `ai_tests::`, `ssh_tests::`, `terminal_tests::` |
| BASE-25 | pass | guard rc=0 (`guard-round3.txt`) |
| BASE-46 | pass | replay on the binary built from the round-3 code |
| BASE-51 | n-a | no experiment this round |

DONE
