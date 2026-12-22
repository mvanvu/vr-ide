# FIX5-CP terminal copy

State: round 1 done, final code checked, see "Results" under "Fix round 1". Uncommitted on top of 07927648 in
`.worktrees/fix5-cp`. Part 2 of these notes (the agent command) was done by another task.

Progress
- 23:31 private GNOME compositor harness built.
- 23:40 baseline measured on `target/release/vr-ide` of the main tree (built 18:53, after HEAD edc4a0e0 of 16:35).
- 23:45 scope change from the leader: D-FIX5-1 (workspace/decisions.md), OSC 52 writes allowed in every terminal, SSH places
  included; a read is never answered; the size stays bounded; the write goes through the app's event path.
- 01:05 (fix round 1) review, notes and code read; design chosen, tests next.
- 01:06 finding 1 reproduced (f1/red-selection.log: 5 red), fixed in vr-term terminal.rs; selection tests green.
- 01:10 findings 2 to 5 written with tests, handed over.
- 01:13 compiled; one older test red and one gap (text not shown last) found, both fixed; 01:15 red proof; 01:18 window proof;
  01:23 fmt, clippy and related tests done.

## Harness (keep, reuse for the green proof)
`qa-artifacts/FIX5-cp/win/`: `bash run.sh <case.py> <vr-ide binary>` starts `mutter --headless --wayland` (46.2, the user's
version) on its own D-Bus, XDG_RUNTIME_DIR and HOME, opens the real vr-ide window there, sends pointer and key events through
Mutter's RemoteDesktop API and reads the clipboard back through the compositor (what a Wayland program would paste).
The user's session, clipboard and vr-ide are not touched. About 25 s a case. Pipe the output through `grep -v portal | tail`.
- `base.py` plain drag, two lines, ctrl+shift+c, OSC 52 write, Shift+drag and plain drag in a mouse program
- `busy.py` drag over a program that redraws its lines, drag while output scrolls, mouse mode left on in a shell
- `xdies.py` kills the private Xwayland, then copies twice
- `wl.py`, `ide.py` the library. `run.sh` of tests/window cannot run here: Xvfb, xdotool and xclip are missing (exit 2).
A script with a wait loop in it must be written with the Write tool, the guard refuses it as a heredoc.

## Root causes (measured on the baseline)
| Case | Baseline result |
|---|---|
| Idle shell: drag + release, two lines | works ("hello", "world\nsecond") |
| Shift+drag over a mouse program | works ("mouse"), no report reaches the program |
| Plain drag over a mouse program | goes to the program (9 reports), nothing copied: D-UX4-3, stays |
| 1. Program prints an OSC 52 write | **lost silently**, clipboard unchanged |
| 2. Drag over a program that redraws its lines (a spinner frame every 100 ms, no mouse mode) | **lost silently**, slow and quick drag |
| 3. Xwayland died once while vr-ide runs | **every later copy fails** until vr-ide restarts |
| Drag while output scrolls | works, the selection follows its text |

1. `Osc52::Disabled` in `term_config` and the dropped event in `Listener::send_event` (crates/vr-term/src/terminal.rs).
2. alacritty drops the selection when a selected line is erased; `Terminal::select_to` then returns early, so the rest of the
   drag selects nothing and `copy_selection` returns without a word. This is the plain-terminal cause that was reproduced: an AI
   session or any program with a live region that does not take the mouse.
3. arboard's X11 worker thread ends with its connection and `set_text` fails from then on. `WindowClipboard` also keeps
   `inner: None` for good when the first connection fails (read in the code, not reproduced).

Honest limits: a copy from an idle shell could NOT be made to fail, so if the user means that exact case the cause is still
unknown. Cause 3 is not what the user has now: the running vr-ide (pid 1462698) still holds a live connection to Xwayland
(`ss -xp`). That Claude Code itself sends OSC 52 was not checked against the real program; a stand-in program was used.
The harness did not test an input method (IBus) or a window after IDE: Reload.
arboard's `wayland-data-control` would not help: Mutter 46 does not offer that protocol (from knowledge, not measured).

## Design (what was built differs only as listed under "Deviations")
crates/vr-term
- types.rs: `pub struct Copies { clipboard: Option<String>, primary: Option<String>, too_long: bool }` (derive Default,
  PartialEq): the newest text per target since the last take. Export it and `MAX_COPY` (1 MiB) from lib.rs. Add to the `Notify`
  doc: a copy calls once more when none was waiting.
- terminal.rs: `Osc52::OnlyCopy` in `term_config` (reads stay denied by the emulator, no `ClipboardLoad` event). `Listener`
  gets `copies: Arc<Mutex<Copies>>` and `copied: Arc<AtomicBool>`. On `Event::ClipboardStore(target, text)` that is not empty:
  set `copied` when the slot was at its default, set `too_long = len > MAX_COPY`, store the text (or None when too long) in
  clipboard / primary by `ClipboardType`. Ignore an empty text, it would only clear the user's clipboard.
  `Shared::mark_dirty` calls Notify when `dirty` was false OR `copied` was set. Needed: a hidden panel is never snapshot, so
  `dirty` stays set and a second copy would otherwise wait and land minutes later over a newer clipboard.
  `Terminal::take_copies() -> Copies` is a `mem::take`.
- `select_to` returns `Option<String>`: the selected text, read under the same emulator lock (no race with the next redraw).
- Anchor for cause 2: `select_start` remembers type, column, absolute line (`point.line + history_size`) and whether the
  alternate screen is on. When `select_to` finds no selection it starts one again from the anchor. No restart when the screen
  kind changed, the line is outside `-history..rows`, or the kept screen of an exited program is shown (`composed`).
  `clear_selection` and a width change drop the anchor. At the scrollback cap the line can be off by what scrolled since; the
  highlight shows it.
crates/vr-ide/src/commands/terminal.rs
- `TermTab::select_to` passes the text on; the release in `handle_mouse` copies that text instead of asking again.
- `refresh`: in both loops (editor strip and panel) after `tab.output.swap`, take the tab's copies; apply them after the
  loops (borrow of `app.terminal`). Hidden tabs included.
- One helper for all copies: `app.clipboard.set`, on error the notice `terminal.copy_failed`; set the clipboard before the
  primary selection, so a reconnect serves both. Never push a notice whose text already stands: error notices do not expire
  and a program in a loop would grow the list without end. Too long: new key `terminal.copy_too_long` in en.toml and vi.toml.
crates/vr-ide/src/clipboard.rs, `WindowClipboard::set`: when `inner` is None or `set_text` fails, connect again and try once
  more. Trap: arboard keeps the dead connection in a global and lets go of it only when a drop sees exactly 3 owners, and the
  dead worker thread is no longer one of them. So: take a second `arboard::Clipboard::new()`, set `inner = None`, drop the
  second, then `new()`. Read from arboard 3.7.0 x11.rs (`MIN_OWNERS`), not tried yet; prove it with `xdies.py`.

## Failure cases
- a write is taken once, `c` and `p` keep apart, the newest wins: test pty.rs::a_program_copies_with_osc_52_and_each_text_is_taken_once
- a read is never answered: test pty.rs::an_osc_52_read_is_never_answered, attach.rs::attach_takes_an_osc_52_copy_and_answers_no_read,
  remote_terminal_tests.rs::remote_terminal_output_copies_to_the_clipboard_but_never_reads_it_or_sets_the_window_title
- over MAX_COPY, empty, broken base64, not UTF-8, unknown target: test pty.rs::osc_52_takes_no_text_over_the_limit_and_no_empty_or_broken_one
- a copy of a hidden terminal lands at once, not later over a newer clipboard: test
  pty.rs::a_copy_notifies_without_a_snapshot_and_a_flood_of_copies_only_once,
  terminal_tests.rs::a_program_copies_to_the_clipboard_with_osc_52_also_from_a_hidden_panel
- a program copies in a loop: same pty.rs test (one call until the copy is taken), terminal_tests.rs::every_copy_that_fails_says_so_once
- a write through an attached PTY (SSH place): the attach.rs and remote_terminal_tests.rs tests above
- the program redraws the selected lines: test selection.rs::a_held_selection_stays_while_the_program_redraws_its_lines,
  terminal_tests.rs::a_drag_over_a_program_that_redraws_its_lines_copies_the_text
- the same after output scrolled: test selection.rs::a_lost_selection_starts_again_on_its_line_after_output_scrolled
- cleared, another width, another screen: test selection.rs::a_lost_selection_stays_lost_after_a_clear_a_new_width_or_another_screen
- the clipboard connection died or never existed: test clipboard.rs::a_copy_connects_again_when_the_connection_died_or_was_never_there,
  a_copy_that_fails_on_a_new_connection_too_is_an_error; the real arboard and X server: window case `xdies.py`
- a failed, too long or empty copy says so, and notices do not pile up: test terminal_tests.rs::every_copy_that_fails_says_so_once,
  a_program_copy_that_is_too_long_says_so_once_and_keeps_the_clipboard, a_drag_that_selected_nothing_says_so
- an old file with `[agent]`: n-a, part 2, done by another task
- sign-out, network loss, queued writes: n-a, no such state here

## Part 2 (agent command): done by another task
Its list of places was in an earlier version of these notes; nothing of it is in this diff.

## Out-of-scope issues noticed
- The vte parser (alacritty) collects an escape sequence without an end in memory with no limit. That is so for every OSC today;
  `MAX_COPY` bounds what vr-ide takes, not what the parser holds.
- A mouse mode left on by a crashed program makes plain drags in the shell go to the program, as in other terminals.
- terminal_marks_tests.rs has a race of its own, see "Not mine" under "Results".
- Full screen (f11) draws no notice row, so a failed copy shows there only after full screen is left (existing decision D325).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| clipboard spy | capabilities.md | `MemoryClipboard` through `term_app()` |
| program with controlled output | terminal_tests.rs | `fifo_program`, `emit`, `ink_frames`, `output_turn` |
| PTY tests in vr-term | tests/common/mod.rs | `spawn`, `wait_for`, `Wake` |

## Second developer
First session: tests of the list above written with API stubs and seen red (`red-term.log`: 6 failed; `red-ide.log`: 8 failed),
then the code. This session (00:28 to 00:50): review of the whole diff against the design, three corrections, final runs.

### Changes by file
- vr-term/src/types.rs, lib.rs: `Copies`, `MAX_COPY`, the `Notify` contract.
- vr-term/src/terminal.rs: OSC 52 writes on, reads off; `Listener::copy`, `take_copies`; `Anchor`, `select_end`.
- vr-ide/src/clipboard.rs: `set_or_reconnect`, `reconnect`.
- vr-ide/src/commands/terminal.rs: `refresh` takes the copies of every terminal; `copy_drag`, `copy_text`, `copy_program_text`,
  `notify_once`, `nothing_to_copy`.
- i18n/en.toml, vi.toml: `terminal.copy_too_long`. docs/usage.md: two lines.
- tests: vr-term pty.rs, attach.rs, selection.rs; vr-ide terminal_tests.rs, remote_terminal_tests.rs, clipboard.rs.

### Corrected in this session
1. "nothing selected to copy" piled up: six drags and keys gave six notices, each shown 5 s in turn. Now it is shown once
   (`notify_once` serves errors and infos). Red first: `red2.log`, 6 notices instead of 1.
2. pty.rs flood test used fixed sleeps and could fail under load (a copy after the take calls Notify again). It now waits for the
   program's exit. Red proof: "always set `copied`" gives 55 calls instead of 2 (`mut2.log`); green 5 of 5 runs after the restore.
3. The comment on `Anchor::line` claimed more than holds: with a full history the anchor stays on its screen row.
Also two clippy errors in terminal_tests.rs (`failed.clone()` in a slice), which the first guard run of this session found.

### Deviations from the design
- `select_to` keeps its signature; the text comes from the new `select_end`, which only the release calls.
- A too long text does not drop a shorter one that waits: the result is what one write after the other gives.
- The anchor compares the width when it is used instead of being dropped on a resize.
- New: a drag to another cell that selected nothing says "nothing selected to copy" (AC-2: never silent). A click stays quiet.

### Checked by reading, no change needed
- Hidden terminal: `copied` is set under the lock of `copies` and swapped after each read chunk, so a copy that comes right after a
  take always calls Notify; a call too many only finds nothing.
- Loop: at most one text per target waits (2 x 1 MiB a terminal), one call until it is taken; a failed copy redraws nothing.
- Reconnect: arboard 3.7.0 x11.rs `Drop` acts at 3 owners; dead worker: global + inner + second = 3; live worker: the drop of
  `second` sees 3. Both end in a new connection.
- `Osc52::OnlyCopy`: alacritty's `clipboard_load` returns before it makes an event.

### Commands (final code, logs in `qa-artifacts/FIX5-cp/`)
```
cargo fmt --all --check                                             exit 0   r2-fmt.log
cargo clippy --workspace --all-targets -- -D warnings               exit 0   r2-clippy.log (after the last edit)
cargo test -p vr-ide --lib -- terminal clipboard i18n               314 passed; 0 failed; 1 ignored   r2-ide.log
cargo test -p vr-term --no-fail-fast                                r2-term.log
  attach 13, pty 26, selection 8 and every other binary: 0 failed
  shell_integration: 2 passed; 11 failed (bash)
```
- The clippy, test and build commands ran through `run-heavy.sh`.
- shell_integration: env-red. The same 11 tests fail on the unchanged base (`base-shell.log`).
- After r2-term.log only terminal_tests.rs changed for good; vr-term/src/terminal.rs was mutated and restored.
- `remote_guard`: not run to its end (`final-guard.log` stops half-way, no failure up to there); left to the batch gate.

### Window proof
`target/debug/vr-ide` built 00:44:33 from the final product code (last product edit 00:37:58; later edits: one test file, and the
mutation, restored byte for byte). sha256 1c81979fd7f71235. Private compositor, clipboard read by another program.
| Case | Before (baseline) | Final code (`win-base-r2.log`, `win-busy-r2.log`, `win-xdies-r2.log`) |
|---|---|---|
| drag, two-line drag | "hello", "world\nsecond" | the same |
| ctrl+shift+c after another program copied | "second" | "second" |
| program writes OSC 52 | clipboard unchanged | "from-osc52" |
| Shift+drag over a mouse program | "mouse" | "mouse", no report to the program |
| plain drag over a mouse program | goes to the program | 9 reports to the program, clipboard unchanged (D-UX4-3) |
| drag over a program that redraws, slow and quick | nothing copied | "answer", "answer" |
| drag while output scrolls | the lines dragged over | the lines dragged over |
| after the X server died | every copy fails | "world", then "second" |

Not proven on a real window: OSC 52 through a real SSH server. It is covered by the attach test and by the remote terminal test
with the suite's fake ssh. No real AI session was used either; stand-in programs were.

### Experiments undone
- `cmp crates/vr-term/src/terminal.rs qa-artifacts/FIX5-cp/r2/vr-term-terminal.rs`: identical after the restore.
- `mine/` of the earlier mutation run: its three vr-term files were identical to the tree at the start of this session.
- `dist` in the worktree is a link made with the worktree, not part of the change.

## Self-review
As of fix round 1.
- Correctness: fixed. A release copied text the user had not seen when the program drew again after the last frame (`Held::shown`).
- Edge cases: ok. Scroll, full history, erased and overwritten lines, new size, other screen, click, word and line kinds, exit of the
  program are tested or listed under "New states". Limit: with a full history and equal lines the nearest one above is taken; the
  highlight shows it before the release.
- Contracts: ok. `Clipboard::set_primary` returns `Result`, `set_at` has a default; every implementation and caller changed.
- Errors: ok. Failed clipboard and primary writes say so once; a failed read reconnects, then pastes the last copy and logs it.
- Security: ok. No read is answered, sizes are bounded, program copies are limited to 4 a second (D-FIX5-1).
- Tests: fixed. One test depended on two steps within 250 ms of real time, one expected the old release.
- Maintainability: ok. One helper for every copy (`copy_done`), one for every connection (`or_reconnect`).
- Performance: ok. The highlighted text is read once a frame while the button is down; not measured for a very long selection.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: 12 of the 13 files of the scope; quick pass 1: 4 files, both findings only |
| BASE-2 | pass | AC-1, AC-2; D-FIX5-8; the trait change is listed in Self-review, Contracts |
| BASE-3 | pass | first round: red-term.log, red-ide.log, red2.log; round 1: f1/; quick pass 1: qp1/red-green.log, red-green2.log |
| BASE-4 | pass | sections Results and Quick pass 1: commands and counts, logs in f1/ and qp1/ |
| BASE-5 | pass | every test, build and clippy through run-heavy.sh; `ps` after the window cases shows no compositor |
| BASE-6 | pass | `rule-checks.sh comments`: no history or name-first line; two long docs of public functions that were longer than 3 lines before (`select_start`, `select_to`) |
| BASE-9 | pass | types.rs `MAX_COPY`; reads refused, pty.rs::an_osc_52_read_is_never_answered |
| BASE-11 | pass | no stash, checkout, restore or reset run |
| BASE-12 | pass | writes only in the worktree and the team workspace |
| BASE-13 | pass | nothing deleted |
| BASE-14 | pass | long runs were background tasks ended by their notification |
| BASE-15 | pass | no process stopped by name; the harness ends only its own children |
| BASE-16 | pass | table Reuse; capabilities.md line "Terminal selection (UX4 TS1)" holds the new API |
| BASE-19 | pass | these notes, continued by every session |
| BASE-20 | pass | grep `copy_selection`, `error_once`: no use left |
| BASE-23 | pass | drag, ctrl+shift+c, program copies: `copy_text` / `copy_primary` -> `copy_done`; paste: `text_or_last` in both clipboards; panel, hidden panel and remote tests |
| BASE-24 | pass | no index or history command run |
| BASE-25 | pass | `cargo fmt --all --check` and clippy clean after the last edit, qp1/red-green2.log |
| BASE-32 | pass | D-FIX5-1 (reads refused), D-FIX5-8 (window case X4), D-UX4-3 (window case P3: 9 reports to the program) |
| BASE-37 | pass | section Results, table Window proof, before and after |
| BASE-38 | pass | rustfmt only on the changed files |
| BASE-46 | pass | section Results: binary hash of round 1. Quick pass 1 has no window case; its evidence is tests and the release measurement |
| BASE-47 | pass | quick pass 1: table Readers |
| BASE-51 | pass | qp1/red-green.log and red-green2.log end their mutations with "restored" (cp back, cmp) |
| BASE-54 | pass | output in qa-artifacts/FIX5-cp/ only; cargo in the worktree target; the throwaway test was moved into qp1/ |
| BASE-56 | pass | no option or setting added |
| COST-1 | pass | run-heavy.sh on every cargo build, test and clippy |
| COST-3 | pass | background tasks ended by their notification; no wait loop |
| COST-5 | pass | nothing left running (`ps`) |
| COST-8 | pass | batched reads; edits by patch files and one perl substitution |
| COST-10 | pass | `rule-checks.sh related-tests` lists by crate name; grep for OSC 52 in all tests: no other test asserts the old rule |
| COST-13 | pass | harness under qa-artifacts/FIX5-cp/win/ |
| COST-16 | pass | output in logs, summaries read; earlier sessions handed over at the limit |
| COST-23 | pass | round 1: two mutation runs, mut1.log and mut3.log (five mutations at once) |
| COST-26 | pass | only the related sets the brief names |
| COST-31 | pass | Failure cases, New states, Self-review |
| COST-37 | pass | the worktree's warm target |
| AC-1 | pass | window cases P1, P4; pty.rs, attach.rs, remote terminal test; a real SSH server not tried |
| AC-2 | pass | window cases S1 to S9, X1 to X4; every_copy_that_fails_says_so_once |
| USER-4 "vr-ide never changes other applications or system settings" | pass | the diff touches only vr-ide's own code |
| USER-21 "never name the user's other projects, hosts or accounts" | pass | tests use words like "hello" and the suite's placeholders |
| USER-25 "user docs in plain, short sentences, no decision IDs" | pass | docs/usage.md, two lines |
| USER-28 "run check/clippy after the last edit" | pass | qp1/red-green2.log |
| BASE-34 "a denied step is reported, never routed around" | pass | quick pass 1: the guard denied one notes command (it read `&` in a `sed` replacement as detaching a process); nothing was detached, the notes were written with the file tools as the brief asks, and it is in the report |
| USER-29 "no sleep-and-tail polling" | pass | background tasks with notifications |

n-a: BASE-7 (no commit in this task) · BASE-8, BASE-17 (no dependency or tool installed) · BASE-10, COST-4, COST-9 (merged into other rules) · BASE-18 (no agent started) · BASE-21, BASE-41 (no secret or credential) · BASE-22 (only one text key, named like its neighbour `copy_failed`) · BASE-26 (no rewrite) · BASE-27, BASE-30, BASE-31 (no shared data or container) · BASE-28 (no third-party code changed) · BASE-29, BASE-40 (no outward system) · BASE-33, BASE-48 (no state of another system claimed) · BASE-35, BASE-45, BASE-52 (leader) · BASE-36, BASE-55 (desktop app without apps scope or e2e suite) · BASE-39 (no schema) · BASE-42 (no runner setting; tests wait on events) · BASE-43 (no access rule) · BASE-44 (no client over a backend) · BASE-49 (no unknown program probed) · BASE-50 (not a verifier) · BASE-53 (no stored value with an expiry) · COST-2 (developer role only) · COST-6, COST-7, COST-19, COST-20, COST-21, COST-24, COST-30, COST-32 (qc, audit or review) · COST-11, COST-28 (no e2e, no quarantined flake) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-15, COST-17 (no snapshot changed) · COST-18 (no full run) · COST-25, COST-39 (no load generator or leaked process) · COST-38 (the brief asked for the related runs)

## Fix round 1
Scratch: `qa-artifacts/FIX5-cp/f1/` (patches, logs, `terminal.rs.good` = vr-term/src/terminal.rs before the `Copied` change,
restored and compared identical after mutation 1).

1. (major) reproduced as the reviewer traced it, no doubt left: `f1/red-selection.log`, 5 new tests red on 07927648, among them
   drag over `spinner` copies "done 1\ndone 2\nspinner", a click copies "ne 1\nspi".
   Cause: the absolute line is wrong for a live region (it stays on its screen row while finished lines scroll out above it), the
   lost selection came back only at the release, and the release moved the end to the pointer even when that had not moved.
   Change (vr-term/src/terminal.rs): `Held` replaces `Anchor`: both ends as a `Place` (line, column, text of the line, history
   length). While the button is down every snapshot puts a dropped selection back (`keep_held`), so the highlight stays on
   screen. A place goes back to its line (moved by what the history grew) if that reads the same, else to its screen row; with a
   full history to the nearest line above, at most a screen up, that reads the same. `select_to` / `select_end` with the pointer
   on the cell it was on do not move the end: a click selects nothing, a release copies the highlight. Another size (width or
   height) or screen: not put back, the release says "nothing selected to copy". `select_end` and the new `select_release` let go;
   `TerminalPanel::end_drag` calls `select_release` (release never seen, focus lost, key).
   Green: selection tests 11 of 12 in `f1/green-selection.log`; the 12th had a mistake of its own (its line scrolled out of the
   view), corrected; it is red with mutation 1 (pointer check off, `f1/mut1.log`).
   UI tests: a_drag_over_a_live_region_that_scrolls_copies_the_highlight,
   a_click_keeps_the_clipboard_while_the_lines_under_it_scroll_or_are_drawn_again, and
   a_drag_over_a_program_that_redraws_its_lines_copies_the_text (changed: the highlight stays).
2. (minor)  `Clipboard::set_primary` returns `Result`; window and system clipboards reconnect
   (`or_reconnect`), OSC 52 clipboard writes `52;p`. One notice through `copy_done` -> `notify_once`; after a failed clipboard
   write the primary one is not tried (`copy_text` returns bool). New text `app.primary_unavailable` (en, vi), because
   "copied inside vr-ide only" is not true for the primary selection. Tests: every_copy_that_fails_says_so_once (c and p),
   osc52_sets_the_primary_selection_and_pastes_the_clipboard.
3. (minor)  `ProgramCopies` in `TerminalPanel`, `COPY_PAUSE` 250 ms. `refresh` merges the copies of all
   terminals (`Copies::merge`, newer `Copied.at` wins per target); inside the pause the newest waits and `wake` is set again, so the
   loop's next pass (16 or 50 ms) comes back; event_loop.rs is untouched. A copy of the user's is seen through
   `Clipboard::set_at` (stamped by every `set`, so the editor, slash and dialog copies count too): a program text older than it is
   dropped. The user's copy is never delayed. Tests: a_burst_of_program_copies_is_slowed_down_and_its_last_text_arrives,
   a_copy_of_the_user_is_never_replaced_by_an_older_one_of_a_program, of_two_terminals_that_copy_at_once_the_later_text_wins.
4. (minor) too-long test waits for the notice and for a short copy after the second long one; the remote test runs the wake pass
   until the clipboard has the text.
5. (D-FIX5-8)  `text_or_last` for `WindowClipboard::get` and `SystemClipboard::get`: a failed read
   reconnects once and reads again; the last copy made in vr-ide only when there is no text or no connection. "No text" keeps the
   connection (`read_text`: ContentNotAvailable and ConversionFailure). `SystemClipboard::set` now reconnects too before it falls
   back to OSC 52, else a paste after a fallback copy would read an older text. Read in arboard 3.7.0 x11.rs: with a dead server
   `is_owner` fails with `Unknown`, so the retry is reached. Unit tests: a_paste_connects_again_and_reads_the_clipboard_...,
   a_paste_of_a_clipboard_without_text_keeps_the_working_connection.

### Results (fourth developer, 01:10 to 01:24)
Status: findings 1 to 5 `fixed`. Compiled without a change; one older test and one gap found, see below.

Changed in this session
- **The held highlight never copies a text the user did not see** (vr-term/src/terminal.rs, `Held::shown`). Checked critically: with the
  highlight put back at every redraw, a release read the emulator, not the last drawn frame. A redraw between that frame and the
  release copied the new text ("spinner 1" while "spinner 0" was highlighted), also when a line is written over without an
  erase. Now each snapshot keeps the text it highlights; a release with the pointer where it was copies exactly that. If the text has
  changed since, the highlight goes, as it would cover the new text. A pointer that moved starts from the screen as it is, and
  the next frame shows what was copied. Test selection.rs::a_release_copies_the_text_shown_last_not_what_the_program_wrote_since.
- shift_drag_selects_in_a_mouse_program_while_it_streams was red: it expected the release to reach on to the line that had scrolled
  under a pointer that did not move ("27..30" while "27..29" was highlighted). That is what finding 1 forbids; it now compares with the
  highlight. A release on another cell still extends (a_drag_selection_survives_streaming_output_and_copies_its_text, unchanged).
- a_copy_of_the_user_is_never_replaced_...: needed two steps within 250 ms of real time. `set_last_program_copy` (test only) holds the
  waiting text instead.
- Two comments shortened after the last test run (comment text only); fmt and clippy ran again after that.

Commands, final code (logs `f1/`)
```
cargo fmt --all --check                                        exit 0   fmt-final.log
cargo clippy --workspace --all-targets -- -D warnings          exit 0   clippy-final.log (after the last edit)
cargo test -p vr-ide --lib -- terminal clipboard i18n          322 passed; 0 failed; 1 ignored   ide-final.log
cargo test -p vr-term --no-fail-fast                           term-final.log
  lib 54, attach 13, pty 26, selection 13, all others: 0 failed
  shell_integration: 2 passed; 11 failed (bash; env-red, the same 11 as on the base)
```
`remote_guard`: not run, left to the batch gate.
Not mine: terminal_marks_tests.rs::ctrl_up_and_ctrl_down_scroll_from_command_to_command failed 1 of 3 runs (ide2.log, "$ c0" instead
of "$ c5"). Read, not measured: `marked_app(.., 1)` goes on at the first prompt drawn, so when the output comes in two reads the
key arrives before the later commands. That file is not in this task.

Red proof, one run (`f1/mutate.sh`, `f1/mut3.log`), files copied back and compared identical ("restored")
| Mutation | Red test |
|---|---|
| paste without a reconnect | a_paste_connects_again_...: "old" instead of "new" |
| pause 50 ms instead of 250 | a_burst_of_program_copies_...: two texts 58 ms apart |
| older program text not dropped | a_copy_of_the_user_...: "unseen" over the user's copy |
| primary error ignored | every_copy_that_fails_says_so_once: no notice for `p` |
| release reads the emulator | a_release_copies_the_text_shown_last_...: "spinner 1" instead of "spinner 0" |

Window proof (`f1/window.sh`, `f1/window.log`), private compositor. `target/debug/vr-ide` built from the restored code, sha256
372aa0e26dc4ab16; later edits: the two comments. New cases: `win/live.py`, X4 in `win/xdies.py`. Before = release binary of the base.
| Case | Before | Now |
|---|---|---|
| S8 drag over a live region that scrolls, held 0.6 s | nothing copied | "spinner" |
| S9 click on the live region / on a finished line that moves | unchanged / **clipboard replaced** | unchanged / unchanged |
| P4 burst of 60 OSC 52 copies | none arrives | last text "burst60", 7 clipboard changes |
| X4 paste after the X server died, another program copied since | old text "hello" | "from another program" |
| X2, X3 copies after it | fail | "world", "second" |
| base.py, busy.py | table "Window proof" above | the same results as in round 1 |
Not proven on a window: a failed primary write (unit test only), `--tui` and a real SSH server.

Nothing is left to do. No compositor or vr-ide of the harness runs (`ps`).

## New states (round 1)
- Held selection: ends at the release, `end_drag`, `clear_selection`, a new press; another size or screen: not put back. An exit of
  the program: the kept screen gets none (`composed`).
- Program text that waits (at most one per target): replaced by a newer one, dropped by a later copy of the user's, kept when its
  tab closes; lost when vr-ide quits within the 250 ms. A failed write is reported and not tried again.
- A text overwritten in place without an erase stays highlighted with its new content while held; the release copies what the last
  frame showed. Its cost: the highlighted text is read once a frame, only while the button is down.

### Failure cases of the brief
- word and line selections, a drag upwards, the history full: a_drag_over_a_live_region_that_scrolls_copies_what_is_highlighted
- a resize during the drag: a_held_selection_the_program_drops_after_a_new_height_stays_lost, the width in a_lost_selection_stays_lost_...
- two terminals at once, a waiting program copy when the user copies: the tests of finding 3

DONE FIX5-CP

## Quick pass 1
Progress:
- started: two findings from review round 1 (held text rebuilt per snapshot; `PRIMARY_UNAVAILABLE` untested).
- measured, changed, red and green done; logs in `qa-artifacts/FIX5-cp/qp1/`.

### Finding 1: held text rebuilt at every snapshot
Measured in a release build (`qp1/qp1_measure.rs.kept`, a throwaway test moved out of the tree; 50x200 grid, medians of 41). A pointer move is `select_to` plus its snapshot plus the frame's snapshot.

| Selected | Line width | Pointer move before | Pointer move after (still screen) |
|---|---|---|---|
| 10,000 | 80 | 36.8 ms | 1.8 ms |
| 100,000 | 80 | 364 ms | 3.0 ms |
| 10,000 | 200 | 56.6 ms | 3.1 ms |
| 100,000 | 200 | 566 ms | 1.9 ms |

Before, one held snapshot took 19 / 168 / 29 / 260 ms; after, 1.2 / 1.6 / 1.6 / 0.9 ms (idle snapshot: about 1 ms). Logs `measure-before.log`, `measure-after.log`.

Change (over 8 ms, so made cheaper):
- A snapshot marks the highlight as `Shown::Live` and builds no text. `Shared::keep_shown` builds it just before the emulator's cells can change: in `change_term` (all reader output) and in `resize`. `held` moved from `Terminal` to `Shared` for this. What a release copies is unchanged.
- `TermTab::select_to` no longer takes its own snapshot; the frame takes it (the reviewer's suggestion). Needed for the case below.

Program still printing while the button is held (10,000 lines, a line every 5 ms, a pointer move every 16 ms; `measure-flood2.log`, two runs each, median):

| Code | Two snapshots per move | One snapshot per move |
|---|---|---|
| old `terminal.rs` | 25.3 / 24.8 ms | 11.5 / 12.2 ms |
| new `terminal.rs` | 27.5 / 27.4 ms | 9.5 / 1.1 ms |

Limit left: while output arrives, the text is still built once per frame that shows it, now on the reader thread under the emulator lock. A move that comes during that build waits for it, so under 8 ms is not guaranteed there (max 15 ms in the new code, one snapshot). With a still screen it is.

### Finding 2: `PRIMARY_UNAVAILABLE` untested
`terminal_tests.rs::every_copy_that_fails_says_so_once`: `BrokenClipboard::set_primary` returns `PRIMARY_UNAVAILABLE`, `p` expects `app.primary_unavailable`. It runs in Vietnamese: the error string equals the English text, so in English the mutation stayed green (`red-green.log`, M3).

### Red then green
| Mutation (undone from a copy, `cmp` checked) | Red test | Log |
|---|---|---|
| no `keep_shown` in `change_term` | `a_release_copies_the_text_shown_last_not_what_the_program_wrote_since` | `red-green.log` M1 |
| no `keep_shown` in `resize` | `a_release_after_a_resize_copies_the_text_shown_last` (new) | `red-green.log` M2 |
| `PRIMARY_UNAVAILABLE` not mapped | `every_copy_that_fails_says_so_once` | `red-green2.log` M3 |

The speed itself has no automated test (a time limit would be flaky); the measurement above is its evidence.

### Commands
- `run-heavy.sh cargo test -p vr-term --test selection`: 14 passed (`red-green.log`).
- `run-heavy.sh cargo test -p vr-ide --lib -- terminal clipboard i18n`: 322 passed, 1 ignored (`red-green2.log`).
- `cargo fmt --all --check`: ok. `run-heavy.sh cargo clippy --workspace --all-targets -- -D warnings`: finished, no warning (`red-green2.log`), after the last edit.
- No window case run this round: the drag now repaints from the frame's snapshot only.

## Readers
| Changed | Readers / callers | Result |
|---|---|---|
| `held` / `Held::shown` | `select_start`, `move_end`, `select_end`, `select_release`, `clear_selection`, `keep_held`, `snapshot_marked`, `keep_shown` | all in `vr-term/src/terminal.rs` |
| emulator cell writers | `change_term` (reader), `resize_with_pixels`; `scroll`, `scroll_to_bottom`, `scroll_to_command` move the view only | both writers call `keep_shown` |
| `TermTab::select_to` | mouse drag in `commands/terminal.rs`, `terminal_tests.rs` (one test) | the frame snapshots the shown tab (`snapshot_active`, `snapshot_slot`) |
