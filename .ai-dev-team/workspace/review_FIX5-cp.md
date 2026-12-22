# Review FIX5-CP (team/fix5-cp 07927648, base edc4a0e0)

Verdict: CHANGES_REQUESTED (1 major, 3 minor). Static review; no test or build run by the reviewer.

## Findings

1. [major] crates/vr-term/src/terminal.rs:313-324 (`Anchor::selection`), :1045 (AC-2) - a restarted selection can start on another line and copy text the highlight did not show.
   Scenario: an Ink-style live region without mouse mode (the case this fix is for). Press on `spinner 1`, buffer row r. The next frame erases the region, writes `done 2` and scrolls by one line. The history grew by 1, so the absolute anchor is now row r-1, which reads `done 2`, while the spinner is still on row r. Each finished line during the drag moves the start one more line up. After the last redraw no highlight is drawn; the release restarts the selection, copies the extra lines and only then shows them. A plain click is hit too: if such a frame lands between press and release, the click replaces the clipboard (before this change nothing was copied). The notes name only the full-history case.
   Fix: keep the pressed line's text and its screen row in `Anchor`. On restart use the absolute line if it still reads the same, else the screen row. A simple selection released on its press cell copies nothing. Tests: a drag and a click over `ink_frames` output that scrolls; the existing `keep me` test must stay green.

2. [minor] crates/vr-ide/src/clipboard.rs:240, commands/terminal.rs:3270 (AC-2) - a program's primary-only write (`52;p`) that fails is only logged.
   Scenario: the X server ended and the program writes `p` alone: no reconnect, no notice. In `--tui` without a display every `52;p` is dropped (`Osc52Clipboard` has no `set_primary`). Minor because AC-1 names the system clipboard and the next normal copy reconnects.
   Fix: let `set_primary` return `Result`, use `set_or_reconnect`, report through `notify_once`; emit `52;p` in `Osc52Clipboard`.

3. [minor] crates/vr-ide/src/commands/terminal.rs:2189-2191 - program copies have no rate limit.
   Scenario: a server program copies 1 MiB in a loop. The loop takes one copy per pass (16 ms panel shown, 50 ms hidden), so memory, wake-ups and notices are bounded. In `--tui` over SSH each pass still writes about 1.4 MB to stdout on the UI thread, so keys lag by the transfer time; in the window each pass takes the selection again.
   Fix: apply program copies at most every 250 ms, keeping only the newest (`Copies` already does).

4. [minor] crates/vr-ide/src/terminal_tests.rs:3204, remote_terminal_tests.rs:660 - the test looks at the screen, then calls `refresh` once.
   Scenario: the reader shows the text (emulator unlocked) before it calls `mark_dirty`. On a loaded CI host the low-priority reader can be preempted there: `tab.output` is still false, `refresh` skips the tab and the assertion fails.
   Fix: wait for the notice or the clipboard with `wake_until`.

## Developer's two silent paths
- Primary write that fails: finding 2, minor.
- Paste after the X server died: older code, not a copy, so outside AC-1/AC-2 and not counted in the verdict. It would be major in its own task: text copied in a browser is silently replaced by old vr-ide text, possibly in a shell, until the next copy. Cheap fix: `WindowClipboard::get` reconnects as `set` does.

## Checked, no finding
- OSC 52 read: `Osc52::OnlyCopy` makes alacritty return before any event; local, attached, SSH and `--tui` share `term_config`; the event is ignored as well.
- Late write: a hidden terminal's copy calls Notify by itself; a closed tab's copies go with it. A NUL or control character is passed on; `encode_paste` drops ESC in a bracketed paste.
- Size: vr-ide keeps at most 1 MiB per target. The parser still collects an unterminated OSC without a limit (older, in the notes).
- Reconnect (arboard 3.7.0 source): one retry, no loop; both owner counts free the old connection, no thread left. If the X worker has not ended yet, that copy fails with a notice and the next one works. The connect runs on the UI thread, as paste already did: it waits for Xwayland to start and could hang on an unresponsive X server. With no X server at all it is an error with a notice. There is no Wayland data-control path; Wayland goes through Xwayland.
- Locks: emulator, then `copies` or `anchor`, never the reverse; Notify only sets flags. A copy after a take always finds the slot empty and sets `copied`: no lost wake-up.
- Full screen shows no notice row, but keeps timed notices until it is left.
- Reconnect tests cover only the retry logic with stubs; the real path rests on the `xdies.py` window run.

## Files read
| File | |
|---|---|
| crates/vr-ide/src/clipboard.rs | read, whole |
| crates/vr-ide/src/commands/terminal.rs | read, diff and its callers |
| crates/vr-ide/src/i18n/en.toml | read, diff |
| crates/vr-ide/src/i18n/vi.toml | read, diff |
| crates/vr-ide/src/remote_terminal_tests.rs | read, diff |
| crates/vr-ide/src/terminal_tests.rs | read, diff and helpers |
| crates/vr-term/src/lib.rs | read, diff |
| crates/vr-term/src/terminal.rs | read, diff, reader loop, selection |
| crates/vr-term/src/types.rs | read, diff |
| crates/vr-term/tests/attach.rs | read, diff |
| crates/vr-term/tests/pty.rs | read, diff |
| crates/vr-term/tests/selection.rs | read, diff |
| docs/usage.md | read, diff |

## Rule check FIX5-CP
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | pty.rs, attach.rs and remote terminal tests; window case P1. No real SSH server tried (in the notes) |
| AC-2 | fail | finding 1 (wrong text), finding 2 (silent primary write); drag, ctrl+shift+c and Shift+drag proven in win-base-r2.log |
| BASE-1 | pass | 13 files, all in the task's area |
| BASE-2 | pass | `Clipboard` trait and `select_to` signature unchanged; `Notify` contract documented |
| BASE-6 | pass | `rule-checks.sh comments` on the Rust files: no history or name-first comment on changed lines |
| BASE-7 | pass | author mvanvu, one commit, no attribution |
| BASE-8 | pass | no manifest or lockfile in the diff |
| BASE-9 | pass | `MAX_COPY`; reads refused |
| BASE-12 | pass | diff only in this repository |
| BASE-16 | pass | Reuse table in the notes; `notify_once` repeats an older inline check in the same file (terminal.rs:1513, 2326, 2672), could serve them later |
| BASE-20 | pass | `copy_selection` has no use left |
| BASE-21 | pass | logs read hold only stand-in text |
| BASE-22 | pass | `copy_too_long` next to `copy_failed` |
| BASE-23 | pass | drag, key and program copies go through `copy_text`; panel, hidden panel and SSH tests |
| BASE-25 | pass | r2-fmt.log, r2-clippy.log; r2-ide.log 314 passed; `remote_guard` left to the batch gate |
| BASE-32 | pass | D-FIX5-1, D-UX4-3 kept |
| BASE-35 | pass | USER-4: only vr-ide's own code; USER-13: no model decision; USER-21: neutral words in tests; USER-25: two short lines in usage.md |
| BASE-37 | pass | before and after table, win-*-r2.log |
| BASE-42 | pass | 10 ms polls with a 30 s hang limit, no fixed sleep behind an assertion; race in finding 4 |
| BASE-45 | pass | AC-1 and AC-2 in 01_spec-fix5.md, with D-FIX5-1 |
| BASE-46 | pass | notes: window runs on the build of the final product code, hash given |
| BASE-47 | pass | `clipboard.set` in commands/terminal.rs only in `copy_text` |
| BASE-56 | pass | no option or setting added |

shell_integration: 11 red in r2-term.log; the notes say the same 11 fail on the base (base-shell.log). Not judged here.

CHANGES_REQUESTED

## Re-check round 1
Commit 83f3341f (parent 07927648). Static review, no build or test run by the reviewer; results are from the logs in `qa-artifacts/FIX5-cp/f1/`.

### Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| 1 major, wrong text copied | fixed | `Held` puts the selection back at every snapshot; a release on the pointer's last cell copies `Held::shown`; a click copies nothing. red-selection.log (red before), term-final.log selection 13 passed, S8 and S9 in window.log |
| 2 minor, silent primary write | fixed | `set_primary` returns `Result` and reconnects; one notice; `52;p` in `--tui` |
| 3 minor, no rate limit | fixed | `ProgramCopies`, 250 ms, newest per target; P4 in window.log: last text arrives, 7 changes for 60 copies |
| 4 minor, test race | fixed | both tests wait for the notice or the clipboard text |
| Paste after the X server died (D-FIX5-8) | fixed | `text_or_last`; X4 in window.log |

### New findings
1. [minor] crates/vr-term/src/terminal.rs:930 (`snapshot_marked`) - the whole held text is built again at every snapshot, on the UI thread with the emulator locked.
   Scenario: press, then a flood pushes 10 000 lines while the button is down and the pointer moves to the bottom. Estimate, not measured: 1 to 2 million cells, some 5 to 10 ms a snapshot, two snapshots per pointer move (`select_to` and the frame). `scrollback` has no upper limit in the settings; at 100 000 lines it is ten times that, and the drag stutters. It ends with the release; without a held button there is no cost.
   Fix: measure once with a full history. If it shows, drop the second snapshot of a pointer move (`TermTab::select_to` refreshes, then the frame does). The `dirty` flag alone cannot tell that the text is unchanged: the reader sets it after it unlocks the emulator.
2. [minor] crates/vr-ide/src/clipboard.rs:313 - no test covers `PRIMARY_UNAVAILABLE` or its text.
   Scenario: `BrokenClipboard` returns `UNAVAILABLE` for the primary target too, so `every_copy_that_fails_says_so_once` expects "copied inside vr-ide only" for `p`. If the mapping breaks, the user reads that untrue text and all tests stay green.
   Fix: let `BrokenClipboard::set_primary` return `PRIMARY_UNAVAILABLE` and expect `app.primary_unavailable` for `p`.

### The points of the brief
1. Copied text = highlight: holds by reading for drags up and down, words, lines, scroll, full history, resize and screen switch (not put back, "nothing selected"). Tab switch, hide, wheel and key end the drag as before. Limits, all visible in the highlight before the release: a live line whose twin stands just above is taken for that twin; with a full history, more than a screen of output after a redraw leaves the highlight on the screen row. A release on another cell copies the screen as it is then, and the next frame highlights exactly that. ctrl+shift+c reads the emulator: a line written over in place since the last frame gives the new text, which the next frame highlights; no finding.
2. The changed test is a correct consequence of AC-2, not weaker: rows 27 to 29 were highlighted and the old test wanted 27 to 30. It still compares the exact text and now also checks the highlighted rows. A release on another cell is still covered by a_drag_selection_survives_streaming_output_and_copies_its_text.
3. Pacing: a waiting text sets `wake` again, so the next timed pass (16 or 50 ms) returns without input, in the window too; no redraw and no extra wake-up. `set_at` marks every user copy (editor, slash and dialog copies too): an older program text is dropped, a newer one passes. Lost only when vr-ide quits within the 250 ms (in the notes).
4. Reconnect: one retry, no loop. A read that times out in arboard (4 s) is "no text", so it is not tried twice: no longer freeze than before. A clipboard without text keeps the connection. No notice on paste; a failed copy gives one.
5. Cost: new finding 1.
6. Texts: en and vi say the same and are clear; the vi text explains the term (middle-button paste).

### Files read
| File | |
|---|---|
| crates/vr-ide/src/clipboard.rs | read, whole |
| crates/vr-ide/src/commands/terminal.rs | read, diff, mouse, copy and drag-end paths |
| crates/vr-ide/src/i18n/en.toml | read, diff |
| crates/vr-ide/src/i18n/vi.toml | read, diff |
| crates/vr-ide/src/remote_terminal_tests.rs | read, diff |
| crates/vr-ide/src/terminal_tests.rs | read, diff |
| crates/vr-term/src/lib.rs | read, diff |
| crates/vr-term/src/terminal.rs | read, diff, snapshot and selection |
| crates/vr-term/src/types.rs | read, diff |
| crates/vr-term/tests/attach.rs | read, diff |
| crates/vr-term/tests/pty.rs | read, diff |
| crates/vr-term/tests/selection.rs | read, diff |

Also, for callees: event_loop.rs (`step`, `background_pass`), alacritty_terminal 0.26.0 selection, arboard 3.7.0 x11.rs.

### Rule check FIX5-CP, round 1
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | P1 and P4 in window.log; `Osc52::OnlyCopy` and `MAX_COPY` unchanged; remote test. A real SSH server and `--tui` not tried on a window (in the notes) |
| AC-2 | pass | S1 to S9, P2, X2 to X4 in window.log; failures give a notice. A failed primary write is proven by a unit test only |
| BASE-1 | pass | 12 files, all for findings 1 to 4 and D-FIX5-8 |
| BASE-6 | pass | changed comments read by hand (the script had no task base for a committed diff): none over 3 lines, no history |
| BASE-9 | pass | base64 only in OSC 52 output; reads refused; size bounded |
| BASE-16 | pass | `or_reconnect` and `notify_once` reused; one new helper, `text_or_last`, serves both clipboards |
| BASE-20 | pass | no use of `Anchor` or `set_or_reconnect` left |
| BASE-22 | pass | `primary_unavailable` next to `clipboard_unavailable` |
| BASE-23 | pass | drag, key, program, hidden panel, two terminals, SSH, paste |
| BASE-32 | pass | D-FIX5-1, D-FIX5-8, D-UX4-3 kept |
| BASE-35 | pass | USER-4: only vr-ide code; USER-13: code decides which text wins; USER-21: neutral test data |
| BASE-42 | pass | polls with hang limits; the 250 ms check is a lower bound, no deadline |
| BASE-46 | pass | window run on the build of 01:20, only two comments changed after it (in the notes); fmt, clippy and tests ran after or on the same code |
| BASE-47 | pass | own search: all `clipboard.set`, `set_primary` and `get` callers go through the changed functions; every drag end lets go of `Held`. The notes have no `## Readers` table |
| BASE-56 | pass | no option added; `set_at` and `Copied::at` are needed for finding 3 |

shell_integration: the same 11 red as in round 1 (environment, per the notes); not judged here.

APPROVED

## Re-check quick pass 1
Commit db581e95 (parent 83f3341f). Static review; no build or test run by the reviewer. Results are from the logs in `qa-artifacts/FIX5-cp/qp1/`.

### Earlier findings
| Finding | Status | Evidence |
|---|---|---|
| 1 minor, held text rebuilt at every snapshot | fixed | a snapshot only sets `Shown::Live`; 10,000 lines of 80: 36.8 ms to 1.8 ms a pointer move on a still screen (measure-before.log, measure-after.log) |
| 2 minor, `PRIMARY_UNAVAILABLE` untested | fixed | red-green2.log M3 is red with the untranslated text, then green |

### New findings
1. [minor] .ai-dev-team/workspace/04_dev_FIX5-cp.md, `## Quick pass 1`, Commands - no real-window run on the changed code (BASE-46).
   Scenario: this commit changes what a release copies and what repaints a drag, but the window evidence of AC-2 (S1 to S9) is from the build before it. No defect was found by reading, so this is missing evidence, not a known fault.
   Fix: run the drag and release cases S1 to S9 once on the batch build that has this commit, before AC-2 is signed off.
2. [minor] crates/vr-term/src/terminal.rs:286 (`change_term`) - the text is now built by the reader thread, which runs at a lowered CPU priority (`lower_own_priority`), while it holds the emulator lock.
   Scenario: 100,000 selected lines, a program printing, every core busy with a build. The UI thread waits for a build that the scheduler runs late, so one pointer move can wait longer than the old build on the UI thread took. Not measured; on a free machine it is better than before (median 9.5 and 1.1 ms against 25 ms). It ends with the release.
   Fix: none needed now; the notes' "Limit left" should name the priority.

### The points of the brief
1. Copied text = text last shown. After creation the emulator's cells change only in `change_term` (parse, marks, leaving the alternate screen, the flush at the end of the output, the replacement after a panic) and in `resize_with_pixels`; own search of every `self.term()` and `shared.term` use. Both call `keep_shown` first, under the same lock. Clear, screen switch and scrollback trim are reader output; an attached PTY uses the same reader. After a program ended nothing writes cells but a resize, so `Live` stays true. The other users of the lock move the view or the selection only, and `select_start`, `move_end` and `clear_selection` replace, reset or drop the held state.
2. `Live` at the release returns the text read then; it equals the old stored text, as no cell changed since the snapshot.
3. Lock: one build per snapshot at most, only if output follows; the slices after it find `Kept`. Not longer than before in work done (see finding 2 for time).
4. Deadlock: order is emulator, then `held`, everywhere; `keep_shown` takes no other lock inside, and `select_release` takes `held` alone. `lock` ignores poisoning. A panic in the build leaves the emulator unchanged and goes to the reader's handler.
5. `select_to` without a snapshot: `route_mouse` sets `app.dirty`, so the same `step` draws, and the panel, the editor area and full screen each snapshot their terminal in that frame. A hidden terminal's drag has ended before. No reader of `TermTab::grid` sits between. A drag and release handled in one step had no frame for that cell: the release copies the text as it is then, and the next frame highlights the same.
6. The Vietnamese test: the two notices differ, `c` and `p` each expect their own, each is tried twice and said once; drag and ctrl+shift+c still expect the clipboard text.

### Files read
| File | |
|---|---|
| crates/vr-ide/src/commands/terminal.rs | read, diff, drag, copy, refresh and fit paths |
| crates/vr-ide/src/terminal_tests.rs | read, diff and the whole changed test |
| crates/vr-term/src/terminal.rs | read, diff, every user of the emulator lock, reader, selection |
| crates/vr-term/tests/selection.rs | read, diff and the held selection tests |

Also, for callers and callees: app.rs (`route_mouse`), event_loop.rs (`step`), the snapshot calls in ui/terminal_view.rs, ui/editor_view.rs and ui/ssh_view.rs, alacritty_terminal 0.26.0 `Term::resize`.

### Rule check FIX5-CP, quick pass 1
| Rule | Status | Evidence |
|---|---|---|
| AC-2 | pass | by reading and by tests: selection 14 passed, terminal, clipboard and i18n 322 passed; the window run on this code is open (finding 1) |
| BASE-1 | pass | 4 files, all for the two findings of round 1 |
| BASE-6 | pass | changed comments read by hand: English, at most 3 lines, no history |
| BASE-16 | pass | `selected_text` reused; one new helper, `keep_shown`, with two callers |
| BASE-20 | pass | `Terminal::held` moved to `Shared`; no use of the old field left |
| BASE-22 | pass | `Shown`, `keep_shown` next to `Held`, `keep_held` |
| BASE-23 | pass | reader output and resize each have a test that was red without the call; the other paths go through the same two functions |
| BASE-42 | pass | new test waits on the screen text with a hang limit; no fixed deadline |
| BASE-46 | fail | finding 1: runtime code changed, no real run after it. Also source copies in `qp1/` (`terminal.rs.new`, `terminal.rs.orig-head`, `clipboard.rs.orig`) |
| BASE-47 | pass | `## Readers` checked against own search; it leaves out `select_release`'s caller `end_drag`, not affected |
| BASE-56 | pass | the three states of `Shown` are all used; no option added |

APPROVED
