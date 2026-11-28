# Review T3: ctrl+c ending an agent leaves a blank AI tab

Verdict: CHANGES_REQUESTED

## Findings

[major] crates/vr-term/src/terminal.rs:433 (`Terminal::write`): any input in the gap between leaving and the reap drops the copy, so the tab goes blank again (AC-6)
Scenario: the user presses ctrl+c three times, or holds it down (key repeat is about 30/s), to quit claude. The 2nd ctrl+c makes claude send `ESC[?1049l`, and the reader stores `alt_left`. Node then runs its exit cleanup, so the child is not reaped yet and `status()` is still `Running`. In that gap the AI key path (`ai/mod.rs` `!s.running()` guard, then `send_typed`, then `TermTab::write`, then `Terminal::write`) still forwards the 3rd ctrl+c, and `lock(&self.shared.alt_left).take()` throws the copy away. The child then exits, `snapshot` finds no copy, and the AI tab is blank above `[exited 0]`. That is the exact bug this task fixes. Holding enter or typing during claude's shutdown hits the same gap. The bottom panel is affected the same way.
Fix: do not drop the copy on the write itself. Drop it only when the program shows it went on reading after leaving. One way: `write` sets an `input_after_leave` flag (only when `alt_left` is `Some`), and the reader drops `alt_left` the first time it parses more output while that flag is set. A shell echoes or prints a prompt, so vim-in-shell still drops it. An exiting agent prints nothing, so the copy stays. Another way: drop on write only when `alt_left` was stored more than N ms ago. Add a test that writes `\x03` again right after the `ESC[?1049l` is seen, before `wait_exit`, using a stand-in that sleeps briefly after leaving and before `exit 0`, and assert the screen is kept.

[minor] crates/vr-term/src/terminal.rs:738 / crates/vr-term/src/alt.rs:104: the position after leaving is wrong once the history is at its cap
Scenario: `line = history_size + cursor.line` is an absolute line, and `compose` maps it back with `line - main.scrollback_len`. When the history is already full (a long-lived bottom-panel tab), lines that the program prints after leaving and that scroll the screen push old lines out without growing `history_size`. `start` then points k rows too low, so later lines such as the "To continue…" text may be left out, or main rows from before the program ran may be included. A fresh AI PTY never reaches the cap, so only an edge case in the bottom panel hits this.
Fix: store the line relative to the bottom of the screen (rows below the cursor) and count the rows that scrolled after leaving, or drop the copy when the reader sees the history at its cap.

## Checked, no finding
- Lock order. `leave` takes term, then alt_left. `snapshot` takes status, then term, then title, releases term, then takes alt_left. `write` takes alt_left only. The listener takes title under term. No path takes them in the reverse order, so there is no deadlock. The copy is stored under the emulator lock, so a snapshot cannot see the main screen without the copy. If exit is seen before the reader parses `1049l`, the mode is still ALT_SCREEN, the live alternate grid is shown, and the next dirty redraw composes the kept screen.
- `find_leave`. The held tail is at most 35 bytes and is flushed at EOF. Params containing `:` or longer than 32 bytes, and `h`, are not a match (a missed match is harmless). `leave` checks ALT_SCREEN before and after parsing, so a 47 or 1047 the emulator ignores stores nothing.
- Memory. At most one grid copy, replaced on each leave, freed on write or when the Terminal is dropped. `snapshot` clones it only while exited and at the bottom.
- vim in a shell. The `:q\r` input comes before vim's `1049l`. The shell is still Running, so no compose happens, and the next keystroke drops the copy (`input_after_leaving_shows_the_main_screen`).
- Other writers on an exited tab (paste, mouse report, wheel in alt mode, terminal keys, auto-switch) are all behind `running()`.
- Scrolling back shows the real history (`display_offset == 0` guard, tested). Enter restarts a new Terminal with no copy (tested).

## Rule check T3
| Rule | Status | Evidence |
|---|---|---|
| AC-6 | fail | Passes for a clean double ctrl+c: alt_exit.rs 4 tests, ai_tests `ctrl_c_ending_an_alternate_screen_agent_keeps_its_screen` at 80x24/120x40/40x12, and the --tui before/after files. A 3rd keystroke in the leave-to-reap gap blanks the tab again (finding 1). |
| copy/drop logic | fail | Copy taken before parsing the reset (`Feed::leave`) and shown only when exited, at the bottom and not on the alternate screen: correct. "Dropped on any write after leaving" also catches input that the exiting program never reads (finding 1). |
| concurrency | pass | Stored under the term lock (terminal.rs `leave`). No reverse lock order (see above). |
| memory | pass | One `Option<Left>` grid, replaced or taken, freed when the Terminal is dropped. |
| vim-in-shell | pass | Shell Running means no compose. Input drops the copy (alt_exit.rs:77). |
| BASE-16 | pass | Reuses `snapshot::capture`/`into_grid` and the test helpers. Reuse table in the notes. `find_leave` differs from MarkerScan, which is justified. |
| BASE-25 | pass | Guard run, rc=0 (`qa-artifacts/T3/guard.txt` per the notes). |
| BASE-3 (red→green) | pass | alt_exit 3 of 4 red before the fix. The ai test is red by mutation (`qa-artifacts/T3/red-ai.txt`). |
| BASE-2 | pass | Public API unchanged. `alt` is private to the crate. |

## Files read
- crates/vr-term/src/alt.rs: read
- crates/vr-term/src/terminal.rs (diff + status/term/write context): read
- crates/vr-term/src/lib.rs: read
- crates/vr-term/tests/alt_exit.rs: read
- crates/vr-ide/src/ai_tests.rs (diff): read
- Callers followed: crates/vr-ide/src/ai/mod.rs (send/paste/mouse), crates/vr-ide/src/commands/terminal.rs (write/send/paste/mouse), crates/vr-ide/src/ai/switch.rs:629
- Notes 04_dev_T3.md, spec AC-6

CHANGES_REQUESTED

## Re-check round 1

Verdict: CHANGES_REQUESTED (one new major, marked uncertain because it depends on the agent's exit time).

Diff read again: alt.rs (`EXIT_GRACE`, `Left::{history,at,input}`, `Left::holds`, unit test), terminal.rs (`write` marks the copy, `Shared.{scrollback,exited_at}`, `snapshot` filters with `holds`, `wait_loop` records the exit time), tests/alt_exit.rs (2 new tests, 1 changed).

### Earlier findings
- Finding 1 (major, a key in the gap between leaving and the reap): **fixed for the reported case.** A 3rd ctrl+c or a held ctrl+c no longer drops the copy when the program exits within 1 s of leaving. `keys_sent_while_the_program_exits_keep_its_screen` proves it: the stand-in turns echo on, sleeps 0.5 s, and gets two more ctrl+c. The developer is right that the echoed `^C` rules out my "drop on output after input" suggestion.
- Finding 2 (minor, history at its cap): **fixed.** `holds` requires `history <= scrollback_len < cap`, or `cap == 0`. A history exactly at the cap with nothing lost also drops the copy, which errs on the safe side. `a_full_history_still_shows_what_came_after_leaving` covers it.

### Concurrency of `exited_at`
- pass. The waiter writes `exited_at` and releases that lock, then sets `status` under the status lock. `snapshot` reads `status` first, then `exited_at`. A snapshot that sees `Exited` is therefore guaranteed to see `exited_at` set. `exited_at` is never locked while another lock is held, so it adds no deadlock.
- If `waitid` returns before the reader parses the last `ESC[?1049l` still buffered in the PTY, `Left.at` is later than `exited_at`. `saturating_duration_since` then gives 0, so `quick` is true and the copy is kept, which is correct.
- `write` checks `status() != Running` before marking, so keys after the reap mark nothing.

### New findings

[major, uncertain] crates/vr-term/src/alt.rs `Left::holds` / `EXIT_GRACE`: a real copy is dropped when the agent takes more than 1 s to exit after leaving, so the tab is blank again
Scenario: the user presses ctrl+c 3 times (or holds it) and claude needs more than 1 s from `ESC[?1049l` to its exit, for example while shutting down configured MCP servers or flushing work. Then `input == true` and `quick == false`, the copy is dropped, and the AI tab shows only the echoed `^C` lines above `[exited 0]`. AC-6 says "never blank". The developer's notes accept this as "a hung exit" (`## Round 1`, New states). It is marked uncertain because I have not measured claude's exit time with MCP servers configured; the developer's replay (no MCP) exited in under 1 s.
Fix: base the decision on who left the alternate screen, not on time. In `Feed::leave`, record whether the PTY's foreground process group (`tcgetpgrp` on the master, the source `foreground_pgid()` already uses) is the root child's own group.
  - (a) The root program itself left: an agent in the AI panel, or a TUI run directly in a tab. Keep the copy whatever keys follow; that program is the one that exits.
  - (b) A child of a shell left (vim in a shell): drop the copy on the first key, with no grace.
This removes both timing errors. The cheaper alternative is to raise `EXIT_GRACE` to about 5 s; its only cost is the cosmetic stale case below lasting longer.

[minor] crates/vr-term/src/alt.rs `Left::holds`: a stale vim screen is shown when a shell exits within 1 s of vim quitting
Scenario: in a bottom-panel shell, the user quits vim and types `exit` (or ctrl+d) within 1 s, or runs `vim f; exit`. The exited view then shows vim's last screen with the prompt and `exit` rows below it, instead of the shell's main screen. The text is still readable and scrolling back shows the real history; only the screen shown is wrong. The foreground-group rule above fixes this too.

[minor] crates/vr-term/src/alt.rs `compose` / `Left.line`: the column count is not checked
Scenario: if the panel or window is resized to a different width after the exit, alacritty re-wraps the main screen. `line` (an absolute line number) can then point a few rows away from the lines written after leaving, so a wrapped "To continue this session…" line can be partly cut or doubled. A change in rows only is covered by the test. Only the layout is affected.
Fix: store `cols` in `Left` and drop the copy (or skip the after-leaving rows) when `main.cols` differs from it.

### Rule check T3 (round 1)
| Rule | Status | Evidence |
|---|---|---|
| AC-6 | fail (uncertain) | The reported burst case is fixed: `keys_sent_while_the_program_exits_keep_its_screen`, and the developer's replay `qa-artifacts/T3/after-round1/exited.txt` shows claude's screen with the echoed `^C`. An exit that takes more than 1 s after keys still blanks the tab (new major). |
| copy/drop logic | pass with note | Copy taken before parsing the reset. Shown only when exited, at the bottom, not on the alternate screen, and `holds` is true. The drop rule now depends on exit time (see the new major). |
| concurrency | pass | `exited_at` is written before `status` and read after it. The copy is stored under the term lock. No lock is ever taken in reverse order. |
| memory | pass | One `Option<Left>` (grid plus 3 scalars), replaced on each leave, freed when the Terminal is dropped. |
| vim-in-shell | pass with note | Typing 1.2 s or more after leaving drops the copy (`input_after_leaving_shows_the_main_screen`). A shell exiting within 1 s shows a stale screen (minor). |
| BASE-16 | pass | No new duplicate. `foreground_pgid` exists if the suggested fix is taken. |
| BASE-25 | pass | Guard rc=0 (`qa-artifacts/T3/guard-round1.txt`, per the notes). |
| BASE-3 | pass | Both round-1 tests red on the round-0 code (`qa-artifacts/T3/red-round1.txt`). |
| BASE-2 | pass | Public API unchanged. |

### Files read (round 1)
- crates/vr-term/src/alt.rs: read (holds, constants, unit test)
- crates/vr-term/src/terminal.rs: read (diff, `write`, `wait_loop`)
- crates/vr-term/tests/alt_exit.rs: read (new and changed tests)
- 04_dev_T3.md `## Round 1`: read

CHANGES_REQUESTED

## Re-check round 2

Verdict: CHANGES_REQUESTED (one major regression: ssh tabs).

Diff read again: alt.rs (`find_switch`, `Left::{cols,root,frozen}`, `holds`, `content`/`fit`/`compose`), terminal.rs (`Feed` enter/leave sampling, `root_in_foreground`, `keep_left_across_width` in `resize_with_pixels`, `write`, `snapshot`), tests/alt_exit.rs (3 new tests, 1 rewritten), vr-term/Cargo.toml (`termios` feature on the existing rustix; no new crate).

### Round-1 findings
- [major, uncertain] slow exit after keys: **fixed.** With `root` true, keys never drop the copy, and the time grace is gone. Covered by `a_slow_exit_after_keys_keeps_the_screen` (2 s shutdown, ctrl+c right after leaving and again at +1.2 s).
- [minor] stale vim screen when the shell exits quickly: **fixed.** In a job-control shell, vim has its own process group, so `root` is false and the first key drops the copy (`a_shell_exiting_right_after_its_child_left_shows_the_main_screen`).
  - Sampling at enter is sound. bash, dash, zsh and fish all call `tcsetpgrp` in the forked child before exec, so the program owns the terminal before it can write `1049h`.
- [minor] width change: **fixed.** `holds` requires `main.cols == cols`. `keep_left_across_width` freezes the view before the re-wrap, or drops the copy while the program is still running. The frozen grid is at most `kept + after` rows, which is under 2 screens. Covered by `a_width_change_after_the_exit_keeps_the_view_in_order` (40 then 120 cols).

### Concurrency (round 2)
- pass. The lock order is now `size`, then `status` (read and released), then `term`, then `alt_left` in `resize_with_pixels`. `leave` takes `term` then `alt_left`. `snapshot` takes `status`, `term`, `title`, releases `term`, then takes `alt_left`. `write` takes `alt_left` alone. Nothing takes them in the reverse order.
- `tcgetpgrp` runs on the reader thread on its own master fd, outside any lock. On Linux, TIOCGPGRP on a master reports the slave's foreground group, the same source `foreground_pgid()` already used.

### Programs run directly in a tab without job control
- An agent in the AI panel, or a TUI run directly: the child is a session leader with its own group, and any helper it starts without job control stays in that group. `root` is true and the copy is kept, which is correct.
- A root program that itself hosts an interactive session is the problem case below.

### New finding

[major] crates/vr-term/src/alt.rs `Left::holds` (`self.input && !self.root`) and crates/vr-term/src/terminal.rs `Feed::feed`: an exited ssh tab shows a stale remote vim screen
Scenario: an SSH tab spawns `ssh` directly as the terminal's program (commands/ssh.rs:690 `spawn_program_env`), so ssh's group owns the PTY and every remote program counts as `root`.
  1. Run `vim f` remotely, `:q`, `ls`, then `exit`.
  2. `root` is true, so the keys never drop the copy. ssh exits and `holds` returns true.
  3. The exited tab (Enter = reconnect) shows the remote vim screen above the `ls`/`logout`/`Connection closed` rows. The real shell history that was on screen is hidden until the user scrolls.
  Before this task, the tab showed its real main screen. The same applies to any directly run host such as `docker exec -it`, `mosh`, or `kubectl exec -it`.
  The round-1 test that covered "the terminal's program goes on in the main screen after keys" was rewritten into a job-control variant, so this case has no test anymore.
Fix: let the spawner say whether the root program hosts other programs. For example, add `SpawnOptions::keep_alt_screen` (or the inverse, `hosts_programs`), true for AI sessions and local tabs. ssh.rs sets it false, and then `root` is forced to false, so keys drop the copy as for vim in a shell. Add a vr-term test: a root program with the flag off runs a child that enters and leaves the alternate screen, gets keys, prints, and exits; the main screen must show.

### Minor (no change requested)
- `Feed` samples `root` when the reader parses the enter, not when the program writes it. A TUI in a job-control shell that enters and quits within the reader's lag (milliseconds) could be sampled with the shell back in the foreground. `root` would then be true and a stale screen could show after the shell exits. This needs a sub-millisecond full-screen program and only affects the layout; noted, no change needed.

### Rewritten test
- The intent of `a_shell_going_on_after_its_child_left_shows_the_main_screen` is clear and correct for the new rule: a `set -m` shell, its child leaves, the shell runs more commands, and only the main screen shows. It overlaps heavily with `a_shell_exiting_right_after_…` (the difference is one more command). The old intent, a root program going on in the main screen, is the uncovered ssh case above.

### Rule check T3 (round 2)
| Rule | Status | Evidence |
|---|---|---|
| AC-6 | pass | `a_slow_exit_after_keys_keeps_the_screen`, `keys_sent_while_the_program_exits_keep_its_screen`, the ai_tests 3-size test, `a_width_change_after_the_exit_keeps_the_view_in_order`, replay `qa-artifacts/T3/after-round2/exited.txt` (per the notes) |
| copy/drop logic | fail | Correct for agents, direct TUIs and job-control shells. Wrong for root hosts such as ssh, where keys never drop the copy (new major). |
| concurrency | pass | Lock order above; `tcgetpgrp` runs outside any lock. |
| memory | pass | One `Left` plus at most one frozen grid under 2 screens, freed with the copy or the Terminal. |
| vim-in-shell | pass | `a_shell_going_on_…`, `a_shell_exiting_right_after_…` |
| BASE-8 | pass | Only a feature added to the existing rustix dependency; the lockfile gains no crate. |
| BASE-16 | pass | Same source as `foreground_pgid()`; the reader uses its own fd because the portable-pty handle is not shared with it. |
| BASE-20 | pass | The removed test was rewritten; there are no other references. |
| BASE-25 | pass | `qa-artifacts/T3/guard-round2.txt` rc=0 (per the notes) |
| BASE-3 | pass | `qa-artifacts/T3/red-round2.txt`: the 3 new tests are red on the round-1 code. |
| BASE-2 | pass | Public API unchanged. Adding a `SpawnOptions` field for the fix would need its constructors updated. |

### Files read (round 2)
- crates/vr-term/src/alt.rs, crates/vr-term/src/terminal.rs, crates/vr-term/tests/alt_exit.rs, crates/vr-term/Cargo.toml: read (this round's diff)
- crates/vr-ide/src/commands/ssh.rs: read (lines 500-700, 448-463, to follow how an ssh tab is spawned and reconnected)
- 04_dev_T3.md `## Round 2`: read

CHANGES_REQUESTED

## Re-check round 3

Verdict: APPROVED

Diff read: vr-term types.rs (`SpawnExtras::hosts_programs` + Debug), terminal.rs (`root = if extras.hosts_programs { None } else { pid }` passed to the reader), tests/alt_exit.rs (`a_host_program_going_on_after_a_leave_shows_the_main_screen`; `stty -echo` moved first in the stand-in), tests/marker.rs (3 struct literals updated), vr-ide commands/ssh.rs (`hosts_programs: true`), ai/mod.rs (`hosts_programs: false`).

### Round-2 finding
- [major] ssh tab shows a stale remote vim screen: **fixed.**
  - With the flag on, `Feed.pid` is `None`, so `root_in_foreground()` always returns false. Every leave the ssh tab shows is then treated as `!root`, and the first key drops the copy.
  - A reconnect spawns again through the same `open()` in ssh.rs, so the flag stays on.
  - The only `SpawnExtras` literals in vr-ide are in ssh.rs and ai/mod.rs. Local tabs use `default()` (false).
- The new test runs both flag values against the same script: the main screen shows with the flag on and the screen is kept with it off. This restores coverage of "the root program goes on in the main screen after keys".

### Stated gap: a local tab whose program is set directly to ssh / docker exec
- **Acceptable as minor.** Local tabs start the user's shell. A typed `ssh` runs under job control, so it is `!root` and handled correctly. The gap needs a user to set the tab's program itself to a host command, which is an unusual setup.
- When it happens, only the layout is affected. The exited view shows the old remote full-screen view above the rows printed after it. No data is lost, and one line of scrollback shows the real screen. The tab stays usable (Enter restarts).
- Fix if wanted later: set `hosts_programs` from a basename list (`ssh`, `mosh`, `docker`, `kubectl`, `podman`) when a tab's program is not a shell. Not requested for this task.

### Concurrency / memory
- Unchanged from round 2. The flag is fixed at spawn and adds no lock and no state.

### Rule check T3 (round 3)
| Rule | Status | Evidence |
|---|---|---|
| AC-6 | pass | ai_tests 3-size test; alt_exit `keys_sent_…`, `a_slow_exit_…`, `a_width_change_…`; replay `qa-artifacts/T3/after-round3/exited.txt` (per the notes) |
| copy/drop logic | pass | Agents and direct TUIs keep the copy. A job-control shell's children and hosts (`hosts_programs`) drop it on the first key (`a_host_program_…`, `a_shell_…` tests). |
| concurrency | pass | No change to the locks since round 2. |
| memory | pass | No change since round 2. |
| vim-in-shell | pass | `a_shell_going_on_…`, `a_shell_exiting_right_after_…` |
| BASE-2 | pass | The new field defaults to false; every literal in the workspace was updated (the guard compiled the workspace, rc=0). |
| BASE-3 | pass | `qa-artifacts/T3/red-round3.txt` |
| BASE-16 | pass | Reuses the existing `SpawnExtras`; no parallel options struct. |
| BASE-25 | pass | `qa-artifacts/T3/guard-round3.txt` rc=0 (per the notes) |

### Files read (round 3)
- crates/vr-term/src/types.rs, crates/vr-term/src/terminal.rs (round-3 lines), crates/vr-term/tests/alt_exit.rs (new test), crates/vr-term/tests/marker.rs, crates/vr-ide/src/commands/ssh.rs, crates/vr-ide/src/ai/mod.rs: read
- 04_dev_T3.md `## Round 3`: read

APPROVED
