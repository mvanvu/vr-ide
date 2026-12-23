# COPY — a mouse selection in a terminal says it was copied

## What was built
- `copy_drag` sets `TerminalPanel::copied_until` (2 s) only when `Clipboard::set` succeeded; a later failed copy clears it. `App::tick` drops it and redraws (the loop already wakes every 16-50 ms, so event_loop.rs is unchanged).
- Shown on the status row in place of the terminal's title (`terminal_view::render_status`, and `ssh_view::render_status` for full screen). That row exists already, so the grid keeps its size and no notice row or error notice is covered.
- Double-click word and triple-click line go through the same release, so they say it too. ctrl+shift+c and OSC 52 copies are not mouse selections and are unchanged.
- D? (COPY): if the clipboard accepts and only the primary selection fails, both the message and the error notice show (the text is on the clipboard).

## Renders at 120x40 (language vi, test backend)
The message is the on-screen text `Đã copy vào clipboard`.
- Normal view, panel at the bottom, last row: `TERM`, then the message, then at the right `1/1 · 120×14 · ctrl+`, the backtick key and the hide word. Tab bar and grid rows above are as before.
- Full screen, last row: `TERM`, then the message, then the f11 exit hint at the right. Tab bar on the first row, grid between.

## Files
crates/vr-ide/src/app.rs
crates/vr-ide/src/commands/terminal.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-ide/src/terminal_tests.rs
crates/vr-ide/src/ui/ssh_view.rs
crates/vr-ide/src/ui/terminal_view.rs
docs/usage.md

## Tests added (terminal_tests.rs)
- a_mouse_selection_says_it_was_copied_without_resizing_the_terminal (grid size same before, during, after; restart; expiry without input)
- the_copied_message_shows_in_full_screen
- a_failed_copy_shows_no_copied_message

Snapshots changed: none.

## Red proof
Before the code the first two tests failed (`left: 0 right: 1`; the full-screen status row had no message); 104 passed, 2 failed. The failed-copy test passes without the feature by nature (it asserts absence).

## Evidence (final code)
- `run-heavy.sh cargo check --workspace --all-targets`: Finished.
- `cargo test -p vr-ide -- terminal notice status i18n cop full_screen ssh_view`: `test result: ok. 482 passed; 0 failed; 1 ignored`, test-exit 0 (log qa-artifacts/COPY/test.log).
- Guard: `cargo fmt --all --check` ok; `cargo clippy --workspace --all-targets -- -D warnings`: Finished, no warnings.
- Experiment: a temporary render-dump test in terminal_tests.rs, undone with `cp` from qa-artifacts/COPY/terminal_tests.rs.bak; `cmp` identical. Its output is in qa-artifacts/COPY/render.log.
- Not verified: a real window or a real Claude Code session (the copy path is unchanged; the message is proven on the test backend only).

## Reuse
| Needed | Looked for | Result |
|---|---|---|
| timed message without a row | notices (app.rs), status rows (terminal_view, ssh_view) | extended the status rows and `App::tick`; notices not used, they take a row |

## Failure cases
- Message shown although the copy failed: `a_failed_copy_shows_no_copied_message`.
- Terminal resized by the message: `a_mouse_selection_says_it_was_copied_without_resizing_the_terminal`.
- Message left standing until the next key: `a_mouse_selection_says_it_was_copied_without_resizing_the_terminal` (expiry by tick, no input).
- Nothing visible in full screen: `the_copied_message_shows_in_full_screen`.

## Self-review
- Grid size: nothing in the layout changes; asserted by test.
- Failure path: the flag is set only on success and cleared before each new attempt.
- Narrow widths: the size and way-out hint give way to the message for 2 s.
- Snapshots and existing tests unchanged.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short` in the worktree lists only the files above |
| BASE-2 | pass | clipboard trait and copy rules unchanged; diff of commands/terminal.rs touches copy_drag and the new field only |
| BASE-3 | pass | Red proof above and in Fix round 1 |
| BASE-4 | pass | Evidence above |
| BASE-6 | pass | round 1: `copy_drag` doc comment 3 lines |
| COST-26 | pass | round 1: related filters only |
| BASE-9 | n-a | no new input or entry point |
| AC-2 | pass | terminal_tests every_copy_that_fails_says_so_once and mouse_selection_copies_and_a_click_focuses in qa-artifacts/COPY/test.log; real-window proof not re-run |
| AC-9 | n-a | copy to the system clipboard is unchanged; no real Claude Code run in this task |
| AC-12 | pass | the four added tests |
| USER-3 "no mockup/design-option round for vr-ide UI work" | pass | built directly |
| USER-13 "vr-ide code makes every decision it can" | pass | commands/terminal.rs copy_drag, no model call |
| USER-21 "docs, code, tests and notes never name the user's other projects, hosts, accounts or company" | pass | added text uses only the existing fake listing |
| USER-25 "user docs use plain everyday language, short sentences, one line per feature" | pass | docs/usage.md, one added line |

DONE COPY

## Fix round 1
1. BASE-1 (fixed): the added `app.focus = Focus::Terminal;` line is gone from `a_drag_in_the_editor_area_grid_selects_and_copies`; that test equals master and passes.
2. BASE-6 (fixed): the `copy_drag` doc comment is 3 lines and keeps why the status row is used.
3. AC-12 (fixed): reproduced. It needs a server name that just fits half the row (`SSH: web-prod.lan`); a very long name falls back to `SSH` and leaves room. While the message shows and the space beside the link segment is narrower than badge plus message, `terminal_view::render_status` takes the whole status row (`app.layout.status`), so the link segment is hidden for those 2 seconds. No new string; row and terminal size unchanged. Full screen (`ssh_view.rs`) draws no link segment and showed the message whole; not changed.

D? (COPY): at that width the link segment (also a reconnect warning) gives way for 2 seconds rather than being shortened; shortening it means editing `ui/status_bar.rs`, outside this round's files.

Test added (terminal_tests.rs): `the_copied_message_is_whole_in_a_narrow_remote_window` (40 columns, two server names, vi and en, panel and full screen; grid size same; row back after 2 s).

Red proof (before the fix): `web-prod.lan Vi full=false:  SSH: web-prod.lan  TERM  …vào clipboard` (1 failed).

Results (final code):
- `cargo check --workspace --all-targets`: ok.
- `cargo test -p vr-ide --lib -- terminal notice status i18n ssh_view`: 392 passed, 0 failed, 1 ignored.
- `cargo clippy -p vr-ide --all-targets -- -D warnings`: ok.
- rustfmt on the changed files: ok (the new test was reformatted after the run; layout only).
- Logs in qa-artifacts/COPY-r1/; its target folder is removed. Snapshots changed: none. Not verified in a real window.

`## Files` is unchanged: the same 8 files.
Rule rows of this round are in the `## Rule compliance` table above.

DONE COPY
