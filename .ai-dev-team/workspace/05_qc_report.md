
## QC T3 - Bug: ctrl+c ending an agent leaves a blank AI tab (AC-6)
Tree: worktree /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a263ea03c5eb97684, base b90dac5 + uncommitted T3 diff (vr-term alt.rs, terminal.rs, lib.rs, tests/alt_exit.rs, vr-ide ai_tests.rs). Engines: cargo tests, PTY driver (tui_drive.py). No window key injector.

| Criterion | Engine | Evidence | Result |
|---|---|---|---|
| AI agent ended with ctrl+c keeps last screen above exit line, enter restarts, 80x24/120x40/40x12 | cargo (App::handle_key + full ui::render, TestBackend) | `env -u BROWSER cargo test -p vr-ide --lib ai_tests::` 47 passed, incl. ctrl_c_ending_an_alternate_screen_agent_keeps_its_screen (qa-artifacts/T3/qc/ai.txt) | pass |
| Terminal-panel program exiting right after leaving alt screen keeps screen; shell after vim shows shell; scrollback shows history; sizes + shrink | cargo PTY tests | `cargo test -p vr-term --test alt_exit` 4 passed (an_exit_on_leaving..., input_after_leaving_shows_the_main_screen, what_is_printed_after_leaving..., a_scrolled_back_view_shows_the_history); `--lib` 29 passed (qc/alt_exit.txt, qc/lib.txt) | pass |
| --tui replay, real claude, before/after | PTY driver | Developer's artifacts before/exited.txt (blank) vs after/exited.txt (claude screen above `[exited 0]`) reviewed. My own replay (qc/after/) on target/debug/vr-ide: 2 attempts, ctrl+c timing did not hit claude's 2-second double-press window (screen still running, no exit); a third attempt was denied by the auto-mode classifier and not retried. Not independently reproduced | developer evidence only |
| Window | - | no key injector; same event_loop::step -> ui::render -> Terminal::snapshot path as --tui | unverified (manual) |

Env-red (not this task): the two BROWSER-env ai_tests fail when BROWSER is inherited; green with `env -u BROWSER`.

## Rule check T3
| Rule | Status | Evidence |
|---|---|---|
| AC-6 | pass (window unverified, manual) | table above |
| BASE | pass | no project file edited by qc; harness outputs only in qa-artifacts/T3/qc |
| COST | pass | related tests only, via run-heavy.sh, no sleep polling, no background process left |

## QC T3 re-check round 1
Tree: same worktree, base b90dac5 + uncommitted T3 diff (round 1); target/debug/vr-ide dated 12:01.
| Check | Engine | Evidence | Result |
|---|---|---|---|
| alt_exit, 6 tests | cargo PTY | 6 passed incl. keys_sent_while_the_program_exits_keep_its_screen (extra ctrl+c while exiting) and a_full_history_still_shows_what_came_after_leaving (qa-artifacts/T3/qc/alt_exit2.txt) | pass |
| vim-in-shell typed >1.2 s after leaving (copy dropped) | cargo PTY | input_after_leaving_shows_the_main_screen sleeps 1200 ms before input and passes | pass |
| vr-term lib | cargo | 30 passed (qc/lib2.txt) | pass |
| --tui replay with stand-in + extra ctrl+c | PTY driver | not run by qc: no known way to point the AI panel at alt-agent.sh, and the earlier qc replay was denied by the classifier. Relied on developer's qa-artifacts/T3/after-round1/exited.txt (real claude: screen content kept above `[exited 0]`, extra `^C` visible, not blank; the driver's screen model garbles some columns). Developer evidence only | not independently reproduced |
Window: unverified (manual), as before.

## QC T1 - Zero-folder workspace, empty --session start, welcome Add workspace button
Tree: main tree /home/rainy/DEV/vr-ide, uncommitted T1 diff on HEAD 7c6367f (task base c3bf26d); target/debug/vr-ide (built 11:54, after the last source edit 11:52). Engines: PTY driver (qa-artifacts/T1/qc/tui_drive.py + env.sh, temp HOME/XDG/VR_IDE_STATE_DIR per scenario), one real window run (Xwayland :0, screenshot only), cargo tests. Real session.toml never touched.

| Criterion | Engine | Evidence | Result |
|---|---|---|---|
| AC-1 empty `--session` start, 80x24 / 120x40 / 40x12, no panic | PTY | qc/a80, qc/a120 (40x12 dump in qc/a120/out too): "No folder open", `+ Add workspace  shift+f1`, START list, status bar "No folder open"; exit 0 | pass |
| AC-1 window | real window | qc/f1/window_empty.png: title "vr-ide", same welcome; SIGTERM -> exit, session.toml `roots = []` | pass |
| AC-2 shift+f1 opens command line `/ws open ` | PTY | qc/a80/out/shift_f1.txt (palette `> /ws open `), 120x40 and 40x12 same. Mouse click on the button: unit test only (the_add_workspace_button_...) | pass (click via cargo) |
| AC-3 open from empty with no question | PTY | `/ws open <dir>` (qc/b1), `/ws add <dir>` (qc/b2; 2nd add of a nested dir refused as designed), `/ws open x.vr-workspace` (qc/b3, title "x", roots restored), mouse click on RECENT row (qc/b4, SGR click) -> workspace, no "Switching workspace" question; ctrl+p after open lists a.txt (qc/e1) | pass |
| AC-3 features without a folder | PTY | new terminal: `pwd` = temp HOME (qc/c1); `/run echo hi` runs in a home terminal (qc/c6_run); ctrl+f12 -> "AI: add a workspace folder first (/ws open or /ws add)" (qc/c4_ctrlf12); `/ai` same notice, `/ai claude` error row in palette (qc/c6_*); project-search notice "Search in Project: add a workspace folder first" (qc/c2/out/ai1); explorer new/rename/delete/paste/cut/copy keys on empty explorer: no panic, `find` listing of HOME before/after identical (qc/c2/before.txt = after.txt; c1 differs only by .bash_history written by the shell I started in the terminal) | pass |
| AC-4 quit saves roots = [], restart empty; folder session restored | PTY | qc/d1: ctrl+q exit 0, `roots = []`, restart shows welcome; `/ws open proj`, ctrl+q, `roots = ["...d1/proj"]`, restart shows proj | pass |
| (e) plain `vr-ide <dir>` | PTY | qc/d1/out/plain.txt: opens dir, exit 0 | pass |
| Related tests | cargo | `env -u BROWSER cargo test -p vr-ide --lib empty_workspace_tests:: session_tests:: welcome_tests::` 64 passed (qc/related.txt) | pass |

Defect D-1 (minor, visible on every empty start): the bottom notice line shows an orange warning `go to file:` with an empty message (window screenshot qc/f1/window_empty.png; PTY qc/a80/out/welcome.txt "go to file:   (Esc)"); it queues in front of the real notice ("(+1 more)"), so the first Esc is needed to read "AI: add a workspace folder first". Cause: with zero roots the index build (crates/vr-fs/src/file_index.rs:219 `readable == 0` -> `IndexMsg::Error(errors.join("; "))`, empty string) reaches `App::drain_index` (app.rs:1804 `warn(format!("go to file: {e}"))`). Not shown with `vr-ide <dir>`. Expected: no index build / no notice with zero folders.

Not verified: mouse click on the button in the live TUI/window (no injector in the window; covered by cargo test), `/find`-style project search via the real key (reached via notice seen on ctrl+r in project scope).

## Rule check T1
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass (stray notice D-1) | table above |
| AC-2 | pass | table above |
| AC-3 | pass | table above |
| AC-4 | pass | table above |
| BASE | pass | no project file edited by qc; harnesses only in qa-artifacts/T1/qc; temp HOME/XDG only |
| COST | pass | one cargo run via run-heavy.sh, light PTY runs, no sleep polling, own window process exited |

## QC T1 re-check round 1
Rebuilt target/debug/vr-ide (cargo build -p vr-ide via run-heavy.sh, ok). `env -u BROWSER cargo test -p vr-ide --lib empty_workspace_tests::` 15 passed (qa-artifacts/T1/qc/related2.txt). PTY 80x24, temp HOME/XDG, no session.toml (qc/r1): the welcome dump has no `go to file:` warning anywhere; ctrl+f12 shows "AI: add a workspace folder first (/ws open or /ws add)  (Esc)" directly, no "+N more". D-1 fixed. Result: QC_PASS T1.

## QC T1 re-check round 2
Rebuilt (ok). PTY 120x40, temp HOME/XDG, no session.toml (qc/r2, qc/r2n): empty start has no `go to file:` warning (count 0); `/ws open <dir with a.txt f1..f3>` -> dashboard shows "master · 4 files" with no ctrl+p (qc/r2/out/opened.txt), identical to a plain `vr-ide <dir>` start (qc/r2n/out/plain.txt "master · 4 files"); ctrl+p then lists a.txt, f1, f2, f3 at once (qc/r2/out/ctrlp.txt). `env -u BROWSER cargo test -p vr-ide --lib empty_workspace_tests::` 16 passed (qc/related3.txt). Result: QC_PASS T1.

## QC T3 re-check round 2
Same worktree (base b90dac5 + uncommitted T3 diff).
| Check | Evidence | Result |
|---|---|---|
| alt_exit 9 tests (incl. shell going on / exiting after child left, width change, slow exit after keys) | 9 passed (qa-artifacts/T3/qc/alt_exit3.txt) | pass |
| vr-term lib | 31 passed (qc/lib3.txt) | pass |
| env -u BROWSER ai_tests:: | 47 passed (qc/ai3.txt) | pass |
| after-round2/exited.txt (developer's real-claude --tui replay, read only) | content kept above `[exited 0] enter: start again`, extra `^C` visible, not blank; driver screen model garbles some columns | developer evidence, not reproduced by qc |
Window: unverified (manual).

## QC T3 re-check round 3
Same worktree (base b90dac5 + uncommitted T3 diff).
| Check | Evidence | Result |
|---|---|---|
| alt_exit | 10 passed (qa-artifacts/T3/qc/alt_exit4.txt) | pass |
| marker | 6 passed (qc/marker4.txt) | pass |
| vr-term lib | 31 passed (qc/lib4.txt) | pass |
| env -u BROWSER vr-ide lib ai_tests:: ssh_tests:: terminal_tests:: | 157 passed (qc/ide4.txt; first invocation errored on cargo's single-filter syntax, rerun with filters after `--`) | pass |
| after-round3/exited.txt (developer's real-claude --tui replay, read only) | content kept above `[exited 0]`, not blank; driver garbles some columns | developer evidence, not reproduced |
Window: unverified (manual).
