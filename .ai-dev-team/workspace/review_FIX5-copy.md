# Verify T COPY — QC_FAIL (0 blocker, 0 major, 3 minor)

The feature works. Every real-window case and related test passes; the three findings are small.

Ran on: branch `team/copy`, uncommitted diff on top of HEAD of `.worktrees/copy`; debug binary
`qa-artifacts/COPY-qc/target/debug/vr-ide`. GNOME Shell 50.1 (mutter 50.1).
Tools: Bash, Python GI (GTK 4), gnome-shell headless, xclip, Pillow, cargo through `run-heavy.sh`. No `mutter`
binary, no wl-clipboard on this machine; `gnome-shell --headless` is the compositor instead.

## Files read
| File | Read |
|---|---|
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/commands/terminal.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/terminal_tests.rs | read |
| crates/vr-ide/src/ui/ssh_view.rs | read |
| crates/vr-ide/src/ui/terminal_view.rs | read |
| docs/usage.md | read |

## Acceptance criteria
| AC | Status | Evidence |
|---|---|---|
| AC-2 | pass | Real window: plain drag, Shift+drag over a mouse-mode program, ctrl+shift+c over another app's copy. Failed copy says so: related tests |
| AC-9 | pass | Real Claude Code 2.1.356 (first screen, empty config, mouse disabled as the user has it): the release text read by xclip, by the compositor, by a GTK Wayland client and by vr-ide's paste |
| AC-12 | pass | `Đã copy vào clipboard` in the released frame of every case, gone 3 s later (idle), grid stays 119×12 |

## Real-window evidence
Each case: a fresh private compositor (own session and system bus, XDG_RUNTIME_DIR, HOME); before the drag another
Wayland application owns the clipboard with a sentinel text; after the release all four readers got the selection.

| Case | xclip (X11) | compositor SelectionRead | GTK Wayland client | vr-ide ctrl+shift+v | Message frame (`win/out/`) |
|---|---|---|---|---|---|
| idle shell | pass | pass | pass | pass | idle-released.png, idle-later.png (gone) |
| Claude Code 2.1.356 | pass | pass | pass | pass | claude-released.png, claude-claude-first.png |
| lines redrawn every 100 ms | pass | pass | pass | pass | redraw-released.png |
| full screen | pass | pass | pass | pass | fullscreen-released.png |
| Shift+drag, mouse-mode program | pass | pass | pass | pass | shift-released.png |
| ctrl+shift+c | pass | pass | pass | pass | chord-released.png |

Full output: `qa-artifacts/COPY-qc/win/out/results.txt`. Harness, reusable on the merged build:
`python3 qa-artifacts/COPY-qc/win/run.py <vr-ide binary> [idle claude redraw fullscreen shift chord]`
(set `TMPDIR` to a short private folder; `HARNESS_OUT`, `HARNESS_LANG`, `CLAUDE_BIN` optional).

Harness note: the two first debug runs of the harness, before it set `DBUS_SYSTEM_BUS_ADDRESS`, let the private
gnome-shell talk to the machine's system bus (it tried to register its session with GDM). The clipboard and the
running vr-ide were not touched. All recorded results come from runs cut off from the system bus.

## Code checks
| Question | Result |
|---|---|
| Never after a failed copy | pass: flag cleared before the attempt and set only when `Clipboard::set` succeeds; the window clipboard returns an error when the system one is unreachable |
| Grid size unchanged | pass: no layout change; test and frames |
| Clears after 2 s without input, restarts on a new copy | pass: `App::tick`; test `a_mouse_selection_says_it_was_copied_without_resizing_the_terminal` |
| Panel, full screen | pass: 40/60/80/120 columns, vi and en, message whole at all of them (dump test on a copy of the worktree) |
| Editor-area and SSH tab terminal, panel open or closed | pass: the press gives that terminal the keys, so the status row is its row (`terminal_view::render_status`, slot `Editor`), at 40 and 100 columns; a real SSH server was not walked |
| Other focus | the message leaves the row when focus moves to another panel within the 2 s; the row then belongs to that panel. A drag always focuses its terminal first, so the message is seen |

Related tests (`terminal notice status i18n cop full_screen ssh_view`, plus two temporary dump tests): 484 passed,
0 failed, 1 ignored (`qa-artifacts/COPY-qc/logs/test.log`).

## Findings
1. [minor] BASE-1 — crates/vr-ide/src/terminal_tests.rs:2561: `app.focus = Focus::Terminal;` added to the existing
   test `a_drag_in_the_editor_area_grid_selects_and_copies`.
   Scenario: the line does not belong to this task; the test passes without it on the same code
   (`logs/focusline.log`), and the notes say existing tests are unchanged.
   Fix: remove the line.
2. [minor] BASE-6 — crates/vr-ide/src/commands/terminal.rs:3242: the `copy_drag` doc comment grew from 3 to 5 lines
   (`rule-checks.sh comments`: long-block).
   Fix: cut it to 3 lines, keeping why the status row is used (it takes no row from the terminal).
3. [minor, from code reading, not rendered] ui/terminal_view.rs:860: in a remote window the link segment takes up to
   half the status row first.
   Scenario: about 40 columns with a long server name -> the row is left with fewer than the 22 cells the vi text
   needs, so it shows as `…` plus its end.
   Fix (if wanted): use a shorter text when the room is too small; cost is one more i18n key per language.

Notes, no action asked: in the terminal UI (not the window) a failed system clipboard falls back to OSC 52 and
counts as copied, so the message shows even if that terminal ignores OSC 52. With only the primary selection
failing, both the message and the error show (developer's `D? (COPY)`), which is right.

## Rule check T COPY
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | fail | finding 1 |
| BASE-2 | pass | no contract or clipboard trait change in the diff |
| BASE-3 | pass | notes red proof: the two new feature tests failed before the code; the failed-copy test asserts absence |
| BASE-6 | fail | finding 2 |
| BASE-9 | pass | no new entry point or input; the text shown is a fixed i18n string |
| BASE-16 | pass | status rows and `App::tick` extended; notes `## Reuse` |
| BASE-32 | pass | D-FIX5-23 (no row taken), D-FIX5-1 and D-FIX5-8 (copy and reconnect paths untouched) |
| BASE-51 | pass | the worktree has only the 8 task files; my experiments ran on a copy |
| COST-26 | pass | notes ran the related filters only; full suite left to the batch gate |
| AC-2 | pass | table above |
| AC-9 | pass | table above |
| AC-12 | pass | table above |
| USER-13 | pass | `copy_drag` decides in code, no model call |
| USER-21 | pass | added code, tests and docs name no project, host or account |
| USER-25 | pass | docs/usage.md: one short plain line |

## Re-check round 1
Verdict: QC_PASS. Base c039c268 (= master) plus the uncommitted diff of `.worktrees/copy`; probe and tests ran on a copy of it (removed afterwards). Test backend only, no real window in this round.

### Files read
`git diff HEAD` of all 8 files (app.rs, commands/terminal.rs, i18n/en.toml, i18n/vi.toml, terminal_tests.rs, ui/ssh_view.rs, ui/terminal_view.rs, docs/usage.md); for context ui/status_bar.rs (link segment), remote/lifecycle.rs (segment texts), app.rs route_mouse.

### Findings
1. BASE-1 test line: fixed. `a_drag_in_the_editor_area_grid_selects_and_copies` is identical to master's.
2. BASE-6 doc comment: fixed. `copy_drag` comment is 3 lines and matches the code.
3. Narrow remote window: fixed. 3600 cases (server names of 1-60 characters; widths 30/40/50/60/80; vi and en; panel and full screen; link live, cut, killed - the last two show the warning segment): message never cut (30 columns included), terminal size and rect unchanged, and 2.1 s later every cell of the status row (text and style, link segment included) equals the row before the copy. No segment leftovers beside the message.
   - Takeover only happens when the message would be cut (example: 12-character name at 50 columns keeps the segment; at 40 it gives way).
   - What is hidden: the link segment (also a disconnected warning) and, at 30 columns, the `i/n` count, for 2 s. The segment has no click target (no mouse handler hit-tests the status row), so nothing undrawn can be clicked and nothing is lost for longer than 2 s. Accepted.
   - Full screen (ui/ssh_view.rs): no link segment drawn; message whole in every case.
No new findings.

Not covered: the `reconnecting (n/3)` and gave-up texts were not produced (they use the same width branch); the editor-area SSH tab was not rendered separately (same function).

### Rule check T COPY
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the existing test equals master; `git status` lists the 8 task files only |
| BASE-3 | pass | developer's red proof for the narrow case; related tests 392 passed |
| BASE-6 | pass | `copy_drag` comment 3 lines |
| BASE-32 | pass | D-FIX5-23: no row taken, 3600 cases keep the terminal rect and size |
| BASE-51 | pass | experiments on a copy only; worktree unchanged |
| COST-26 | pass | related filters only |
| AC-12 | pass | probe above |
| USER-21 | pass | added test names use made-up `.lan` / `example.com` servers |

Evidence: `cargo test -p vr-ide --lib -- terminal notice status i18n ssh_view`: 392 passed, 0 failed, 1 ignored (qa-artifacts/COPY-qc2/logs/test.log). `cargo fmt --all --check`: exit 0. Probe: `CASES 3600 BAD 0` (logs/probe.log, source qa-artifacts/COPY-qc2/probe.rs).

QC_PASS COPY
