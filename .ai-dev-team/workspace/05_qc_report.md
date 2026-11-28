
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

## QC T8 (keys, AC-14 / AC-15)
Tree: worktree /home/rainy/DEV/vr-ide/.claude/worktrees/agent-a5678d1a256a68ae2 (HEAD 7e0f00a + uncommitted T8 changes), own target dir, `cargo build -p vr-ide` ok. Temp HOME/XDG, project = 2 folders p1 (a.txt, sub/b.rs) and p2 (c.txt). Engine: PTY driver (copy of T1's with an added kitty answer: replies `ESC[?0u ESC[?62;c` to the query, so the app enabled kitty flags: marker `kitty_query_answered` in qa-artifacts/T8/qc/s*/out). No project file touched.

| Criterion | Evidence | Result |
|---|---|---|
| AC-14 ctrl+shift+s (ESC[115;6u), no active folder | s1: "Project" content-search box over both folders | pass |
| AC-14 ctrl+shift+s scoped to active folder | s2/out/search_p1.txt: header "Project: p1" after opening p1/a.txt | pass |
| AC-14 ctrl+shift+r (ESC[114;6u) same scope | s2/out/replace_p1.txt: "Project: p1" + Replace row "enter preview" | pass |
| AC-14 space space = go to file | s3/out/spacespace.txt: Go to File list (a.txt, b.rs, c.txt) | pass |
| AC-14 ctrl+n by focus | editor focus: s4 ctrl_n_editor "New File - File name (in p1)"; terminal focus (ESC[110;5u): tabs "1 bash" -> "1 bash, 2 bash" (term_ctrl_n) | pass |
| AC-14 ctrl+w by focus | terminal focus: tab 2 closed (term_ctrl_w), last one closes the panel (term_ctrl_w2); editor focus: file tab closed (s5 ctrl_w_editor) | pass |
| AC-14 zero folders notices | TUI cannot start with zero folders (cwd becomes the folder; s6 shows the cwd as folder, search opened over it, as expected). Covered by test `without_a_folder_search_replace_and_new_file_ask_for_one` (asserts notice "<what>: NO_FOLDER", no find box/dialog) | pass (cargo), unverified in the live TUI |
| AC-15 space space only go to file; space i no edit | s3/out/space_i.txt: stays READ, hint "space space: go to file" | pass |
| AC-15 ctrl+i (ESC[105;5u) edits | s3/out/ctrl_i.txt status EDIT; typed x edits buffer | pass |
| AC-15 read-mode notice names new key | s4/out/readnotice.txt: "Read mode: ctrl+i to edit" | pass |
| Window (vr-window) | no key injector: covered by `window_only_chords_stay_distinct`; live window keys unverified(manual) | unverified(manual) |

Cargo: `context_keys_tests::` 15/15 pass; `vr-window input` 17/17 pass; `vr-config` 29+8 pass, 0 failed. No flaky tests.
Non-kitty fallback (legacy tab != ctrl+i, hint pointing to palette) covered by tests `a_legacy_tab_is_not_ctrl_i`, `the_read_mode_hint_names_ctrl_i_or_the_palette_in_a_legacy_terminal`.

## Rule check T8
| Rule | Result |
|---|---|
| BASE-50 no project-tree edits; harness in qa-artifacts/T8/qc | ok |
| BASE-14 / BASE-15 no polling, no kill of others | ok |
| COST heavy commands via run-heavy.sh | ok |
| BASE-17 no data committed to a shared DB/app | n/a |

## QC T8 re-check (D44)
Same worktree (rebuilt, ok), kitty-replying PTY driver, scenario qa-artifacts/T8/qc/r1/out.
- ctrl+shift+f (ESC[102;6u) with a.txt open: "Project: p1  needle" (f_p1; the result rows were not yet drawn in that dump, but the scope label is right and ctrl+shift+r shows the p1 result list); pass.
- Query "needle" kept, active file closed (ctrl+w), ctrl+shift+f: "Project  needle  2 results in 2 files" (p1/a.txt, p2/c.txt) = searched again over all folders (f_all); pass.
- ctrl+shift+s (ESC[115;6u): Save As dialog, name "p1/a.txt" (saveas); pass.
- ctrl+shift+r: Replace, scope "Project: p1", 1 result (ctrl_shift_r); pass.
- ctrl+f: "File  needle" in-file find (ctrl_f); ctrl+r: "File" + Replace row (ctrl_r); pass.
Cargo: `context_keys_tests:: search_tests::` 52/52; `vr-window input` 17/17; `vr-config` 29+8, all pass.
Rule check T8 re-check: BASE-50, BASE-14/15, heavy via run-heavy.sh: ok.

## QC R3
Engine: cargo test + strace -f harness (no browser). Tree: worktree agent-aef0b65f7465c7fdd (uncommitted R3 diff). Artifacts: $TEAM_WS/qa-artifacts/R3/qc/ (run.sh, run.log, strace_fenced.txt, strace_external.txt, scratch crate src/main.rs).
- Flakiness: `cargo test -p vr-core` x2: lib 169 pass / 2 ignored both runs; tests/fence.rs 8/8 both runs. `--test fence -- --test-threads=8`: 8/8. No flaky test.
- AC-R17 (fence refuses decoy, relative, `..`): harness armed with an allowed temp dir; Document::open(decoy), save_as(decoy), save_as("rel.txt"), save_as(allowed/../x.txt), Watcher::watch(decoy file), watch(decoy dir), watch("rel"), watch(allowed/..) all refused. Control: save_as inside the allowed dir succeeds. strace -f (openat/rename/unlink/mkdir/statx/inotify_add_watch...): 0 syscalls mention the decoy dir; 0 mention rel.txt/x.txt (refused before any syscall). Decoy file unchanged (content "orig", no new files).
- AC-R7 (remote document never touches local disk): External document (from_bytes) save, save_overwrite, reload, save_as all return NotLocal ("the document is not a local file"); to_bytes returns the buffer. strace: 9 lines total, 0 reference the decoy path or file; decoy unchanged.
- Note: save/reload on the External doc were not given a refused-path check beyond NotLocal (it short-circuits first), which is what AC-R7 asks for.

## Rule check R3
| Rule | Result | Evidence |
|---|---|---|
| AC-R7 | PASS | NotLocal x4 + strace 0 decoy syscalls |
| AC-R17 | PASS | 8 refusal cases + strace 0 decoy syscalls; fence.rs 8/8 |
| BASE-50 | PASS | no file added/edited in project or worktree; harness only under $TEAM_WS/qa-artifacts/R3/qc/ (scratch crate has its own target dir there) |
| BASE-14/15 | PASS | one background heavy run via run-heavy.sh, no polling |
| BASE-17 | N/A | no database/app data committed; temp decoy dir removed |

QC_PASS R3
- T8 post-merge (HEAD 890b8d0): `ai_tests:: context_keys_tests:: search_tests:: terminal_tests::` 156 passed, 0 failed; `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0 (only 2 vr-term manifest unused-dependency warnings, not errors).

## QC R3 re-check round 1
Artifacts: qa-artifacts/R3/qc/ (run2.sh, run2.log, strace2_fenced.txt, strace2_external.txt).
- `cargo test -p vr-core`: lib 170 pass / 2 ignored; tests/fence.rs 10/10.
- Harness updated for to_bytes -> Result (External doc: Ok(bytes), save/save_overwrite/reload/save_as all NotLocal, 0 decoy syscalls, decoy unchanged).
- Fenced cases all still refused (open, save_as decoy/relative/`..`, watch decoy file/dir/relative/`..`). New: symlink in allowed dir -> decoy dir: watch(link), watch(link/decoy.txt), watch_dir(link) all refused.
- strace on the symlink case: 0 openat/statx/stat/inotify_add_watch/rename/unlink/mkdir on the decoy. 7 readlink calls resolve the link and its target (metadata-only path resolution by the resolved-path check; no content read, no watch, no stat of the decoy). Strict "0 syscalls on decoy" holds for the non-symlink cases; for the symlink case only readlink touches it. Informational, not a defect.
- Decoy unchanged ("orig", no new files).
QC_PASS R3 (round 1)
- R3 post-merge check (5ce43df): PASS. build --workspace ok; vr-core lib 170 pass/2 ignored + fence 10/10; fmt --check exit 0; clippy -D warnings exit 0 (only manifest-level unused-dependency notices from the empty R1 crates). Log: qa-artifacts/R3/qc/run3.log

## QC T5
Engine: real `vr-ide --tui --session` in a PTY (driver `qa-artifacts/T5/qc/tui_drive.py`, scenarios `run.sh`/`run2.sh`/`env.sh`, dumps in `qa-artifacts/T5/qc/<scenario>/out/*.txt`), temp HOME/XDG/state per scenario. Binary `target/debug/vr-ide` of the worktree is newer than every source file (no rebuild needed). Window (:0): no key-injection tool (`xdotool` absent); the developer's `window.result` run is not re-done here. Lightpanda/browser not applicable.
Note on the harness: Enter within the modal settle time after the popup opens (or within the repeat gap of the last Enter) is ignored by the existing `enter_is_not_deliberate` guard; scripts wait 0.6 s. Not a defect.

| Check | Result | Evidence |
|---|---|---|
| shift+f1 opens popup (80x24, 120x40, 40x12) | pass | s1..s6, z120/z40 `picker.txt`: "Add Workspace" popup, `~`, `..`, folders, [Open this folder] [Cancel], key hint |
| click on "+ Add workspace" opens popup (3 sizes) | pass | s8 (80x24), y120, y40 `clicked.txt` |
| up/down/enter go in; backspace on empty input and `..` row go up | pass | s2 (enter alpha, up to `..`, enter, back at `~`), s4 (`..` from ~/proj), s5 (backspace up from ~/unread) |
| typing filters | pass | s0 run: `be` shows only beta/; `no folder matches` row on a miss (s9) |
| leading `.` and ctrl+t show hidden | pass | s1 `dot_filter`: only `.hid/`; ctrl+t `[x] hidden` lists `.hid/`, second ctrl+t restores |
| typed absolute path, `~/x`, followed | pass | s4 `~/proj` shows "enter: go to ~/proj" then enters it; s6 absolute path likewise |
| ctrl+o and [Open this folder] pick | pass | s10/s11: typed `~/proj` + ctrl+o opens workspace; s8, y120, y40: click on [Open this folder] after entering proj; `session.toml roots = [".../home/proj"]` after ctrl+q; dashboard "master · 2 files" (80x24, 120x40; hidden at 40x12 by layout, session.toml names it) |
| Esc cancels, nothing changes | pass | s1 `esc`, s11 `after_esc`, y120/y40 `esc_welcome`; session.toml `roots = []` (s9 after Esc) |
| unreadable folder (chmod 000) notice row | pass | s5 `unread`: "cannot read: permission denied", `..` still works |
| >20k entries bounded with notice | pass | s9: 25000 sub-folders created in temp, picker shows 20002 rows (`..` + 20000 + notice), "first 20000 entries only"; UI responsive; folder deleted afterwards (`ls s9/home` shows no `big`) |
| accounts dir never appears | partial/observation | s7: contents never listed: entering `state/accounts` shows "private folder: not listed", and a typed path into it is only "go to" (no listing). The folder name `accounts/` itself is listed in its parent `state/` (design: SEC-16 hides contents, not the folder). No account names leak. |
| pick with terminal running asks the usual question | pass | s11: "Switching workspace closes 1 terminal." [Continue] [Cancel]; Esc keeps proj; with nothing running the pick switches without a question (s10) |
| pick with unsaved files asks | not run live; unit test `a_pick_with_unsaved_work_asks_first` passes (same `/ws open` path as the terminal case, verified live) |
| wheel / double click | unit test only (`folder_picker_mouse_click_double_click_and_wheel`) |
| related tests | pass | `env -u BROWSER cargo test -p vr-ide --lib -- folder_picker:: empty_workspace_tests:: welcome_tests::` 66 passed, 0 failed (`qa-artifacts/T5/qc/related.log`, run via run-heavy.sh) |

AC-2: pass (button click and shift+f1 on welcome open the folder picker, which replaced the command-line action per D5; picked folder opens as workspace).
AC-8: pass for everything exercised; two items by unit test only (unsaved question, wheel), window render not re-run.
Cleanup: all PTY children exited (driver kills them); the 25k test folder removed; chmod 000 folders are inside the QC temp dirs only. No project-tree file changed (files only under `$TEAM_WS/qa-artifacts/T5/qc/` and this report).

## Rule check T5
| Rule | Status | Evidence |
|---|---|---|
| AC-2 | pass | s8/y120/y40 click, s1..s6 shift+f1 |
| AC-8 | pass | table above |
| SEC-16 (private accounts dir) | pass (note) | contents not listed; folder name visible in parent |
| BASE-14 | pass | long runs foreground-short; no waiting loops |
| BASE-15 | pass | only own PTY children, all exited |
| BASE-17 | pass | 25k-folder probe removed, count shown (6 entries remain in temp home) |
| BASE-19 | pass | results written after checks |
| BASE-35 | pass | temp HOME/XDG only |
| BASE-50 | pass | no project file edited |

QC T5 post-merge (41901e2): related tests incl. slash_tests/context_keys_tests/workspace_ui_tests 174 passed, 0 failed, 1 ignored; fmt+clippy guard exit 0; --tui 80x24 replay: shift+f1 picker, ctrl+o picks proj, ctrl+shift+f opens Project search (qa-artifacts/T5/qc/p1). PASS.

## QC R2
Engines: cargo test (via run-heavy.sh), scratch crate `qa-artifacts/R2/qc/` (path dep on vr-proto, outside the project tree, own target dir; logs `run-main.log`, `run-fuzz.log`, `build.log`). No project file touched (BASE-50). No browser: not a UI task.

| Criterion | Evidence | Result |
|---|---|---|
| `cargo test -p vr-proto` | codec 33 passed, golden 4 passed, exit 0 (41.7 s) | PASS |
| AC-R22 oversized frame | 262145-byte Req/Res/Data header (300 KB of body available) -> `Oversized{262145}`, reader consumed exactly 9 bytes; same for u32::MAX; incremental decoder errors on the 9 header bytes alone | PASS |
| AC-R22 / SEC-R6 Data cap | 65537-byte Data (both sides) -> `BadBody(Data)`, 9 bytes consumed; 65536 Data and 262144 Req accepted | PASS |
| AC-R22 unknown kind | unknown kinds refused (dev test `unknown_kinds_are_refused` green; fuzz exercised random kind bytes) | PASS |
| AC-R22 / SEC-R5 pre-marker cap | right marker after 65536 noise bytes accepted; after 65537 and 70536 -> `StartGarbage`, at chunk sizes 1, 4096, 1 MiB; endless noise errors at 66000 B fed; tail held = 4096 | PASS |
| SEC-R5 nonce | login banner + MOTD + fake valid frames + marker with WRONG nonce + fake frames + right marker: only the right marker accepted, bytes after it returned exactly, dropped = 185 = pre-marker length, at 8 chunk sizes (1..whole); wrong-only marker and mangled-prefix marker never accepted | PASS |
| SEC-R6 no panic, bounded memory | 10 MB random bytes x2 sides, 10 MB with spliced valid-looking headers x2 sides, 10 MB to MarkerScanner, random chunk sizes 1..70000: no panic, exit 0; harness max RSS 2480 KB for the fuzz run (5256 KB for the functional run incl. 1 MiB buffers); worst decode allocation in dev tests 606212 B | PASS |
| Round trip all variants | 33 client + 53 server sample messages (every ClientMsg/ServerMsg/Request/Response/RpcError/Event variant, from the golden set) encode -> decode -> equal | PASS |
| Field limits | at limit round-trips and one past gives `Bound(field)` with 0 bytes written: Hello.client 256, OpenRoot.path 4096, Stat.rel 4096 (+NUL, `..`, leading `/`), Delete.rels 1024, Which names 8 / name 64, GitRun args 64 / arg 4096, WatchSet 1024, DirBatch 16384, Data 65536; dev test covers all 66 table rows | PASS |

Observation (not a defect against the criteria): `GitRun.stdin` documents a 1 MiB cap but the 262144 frame cap refuses it first (`Oversized{1052684}`); 200000 B round-trips. The effective limit is the frame cap; R-later tasks (git) must chunk stdin or lower the documented cap.
Observation: fuzz decode errors are counted, not logged; errors carry kinds/field names only (no peer bytes), consistent with AC-R22's no-content-in-notices.
Not verifiable in R2: "one notice", "no local file written", "path not beneath a workspace folder" are connection/session behaviour (R5/R6, vr-core fence).
Also noted from dev notes (not re-verified): rand 0.10.4 in Cargo.lock is under 14 days old (dev-dependency via proptest), leader to decide on `cargo update -p rand --precise 0.10.3`.

## Rule check R2
| Rule | Check | Result |
|---|---|---|
| SEC-R5 | nonce marker, 64 KiB pre-marker cap, 4 KiB raw tail | PASS |
| SEC-R6 | bounded header/body/list decode, any decode error -> `ProtoError`, 40 MB hostile input, no panic | PASS |
| SEC-R7 | server cannot send request kinds (direction checks, dev exhaustive test) | PASS (dev test) |
| BASE-50 | no project-tree file added/edited by QC | PASS |
| BASE-17 | no database or app state touched | n/a |
| BASE-8 | rand 0.10.4 under 14 days (dev-dep only), reported by dev | FLAG for leader |

QC_PASS R2

## QC R4
Engines: shell + cargo only (no UI). Artifacts: $TEAM_WS/qa-artifacts/R4/qc/ (build.txt, tamper-test.txt, release.txt, harness/, harness-run.txt).
| Check | Result | Evidence |
|---|---|---|
| `scripts/build-server.sh` (run-heavy) | pass | exit 0, `build-server: check passed`; hashes equal the dev hashes (dev-before.txt) |
| `file`: static + stripped, both triples | pass | x86-64 and aarch64 "statically linked, stripped" |
| `--check` clean | pass | rc 0 |
| Tamper 1 byte of x86_64 vr-server | pass | `--check` rc 1 `FAIL ... sha256 differs`; fresh `cargo test -p vr-remote builds::` 34 passed with `cargo:warning: dist/server/manifest.toml ignored: ... sha256 differs`; restored by rebuild, hashes identical to before |
| `--release` with VR_SERVER_DIST / VR_SERVER_RELEASE_MANIFEST in qc/ | pass | `sha256sum -c SHA256SUMS` both OK; hashes = dev hashes; override manifest has the same hashes + sizes |
| Committed server-release.toml unchanged | pass | `cmp` identical; `git status` shows only build.rs, builds.rs, 2 scripts, notes |
| FIFO at first lookup location | pass | scratch harness (own crate, path dep, 5 s watchdog) against the real compiled table: FIFO, directory, tampered file at first location each -> `HelperFileMismatch`, no hang; good copy at 2nd location does not rescue a bad 1st; good at 1st -> Ok |
| install.sh | skipped | `--root` exists but it builds all of vr-ide in release, runs `cargo install` (uses ~/.cargo registry/cache), needs GTK; not run, as allowed |

Observation (not a defect): the brief expected a fresh `builds::` run on a tampered dist file to report `HelperFileMismatch`. Actual design: build.rs refuses the stale dev manifest at compile time (warning, table falls back to empty/Missing -> runtime `NoHelperBuild`), so it fails closed earlier. `HelperFileMismatch` for a file that disagrees with the compiled table is proven by the harness and the unit tests (tampered_or_truncated_file_beside_the_app_refuses, non_regular_candidate_refuses_without_blocking). One wrinkle: the dev-hash test skips (prints "skip") rather than fails in that state; `--check` is the tamper detector.

## Rule check R4
| Rule | Status | Evidence |
|---|---|---|
| BASE-5/10 | pass | heavy commands via run-heavy.sh, builds:: tests only |
| BASE-14 | pass | background tasks, turn ended, no polling |
| BASE-15 | pass | stopped nothing |
| BASE-17 | pass | no data committed to a DB or app; FIFO/layout files only under qc/layouts |
| BASE-18 | pass | no agents |
| BASE-19 | pass | results recorded as checked |
| BASE-50 | pass | no tracked file added/edited (git status unchanged); only dist/ (ignored) rebuilt, scratch crate under $TEAM_WS |
| SEC-R2 (local side) | pass | compiled hash/size is the anchor; tampered, FIFO, dir at first location refused; no fallback past a bad packaged file |

## QC R4 re-check round 1
Artifacts: qa-artifacts/R4/qc/ (recheck-test.txt, harness-run2.txt).
| Check | Result | Evidence |
|---|---|---|
| `cargo test -p vr-remote builds::` | pass | 44 passed, 0 failed |
| `build-server.sh --check` | pass | both triples ok, rc 0 |
| `--check-binary /bin/sh` | pass (refused) | rc 1, "not statically linked: ... dynamically linked" |
| `--check-binary` on both dist helpers | pass | rc 0, "static, stripped" each |
| Harness (real compiled table, 5 s watchdog): FIFO / directory / tampered file at first location | pass | each `HelperFileMismatch`, no hang; bad first location not rescued by good second; good first = Ok |
| New: plain file named `server` beside fake exe | pass | treated as absent (ENOTDIR), falls through to the dist fallback, Ok; not HelperFileMismatch |
| install.sh tests (read, not run against real ~/.cargo) | covers no-zig path | FakeRepo copies the scripts into a tempdir, fake `cargo`/`pkg-config` on a PATH of `fakebin:/usr/bin:/bin` (excludes ~/.local/bin zig), `HOME` = tempdir, `--root` = tempdir/prefix, env cleared. Three tests: matching dist used, stale dist ignored with a download notice, no dist/no release says no helper (plus an old share helper being removed). Not covered: the with-zig build path and the missing-GTK message (no test seen). |
Note: the dev `dist/` and cache copies are now skipped on mismatch, only the two packaged locations refuse; consistent with the doc comment and tests.

QC R4 post-merge: cargo build --workspace pass, builds:: 44 passed 0 failed, fmt --check + clippy -D warnings pass (exit codes in qa-artifacts/R4/qc/pm-rc.txt).

## QC R9
Engine: cargo test + scratch harness crate (`qa-artifacts/R9/qc/`, outside the tree, path dep on vr-git) + strace. Tools: Bash, Read, Write; no browser needed.
| Check | Result | Evidence |
|---|---|---|
| `run-heavy.sh cargo test -p vr-git` | pass | lib 28, exec 5, fence 5, read 14, security 27, worker 9 ok, bench 1 ignored; 0 failed |
| check_args, 24 hostile vectors (`-c core.pager=sh`, `--exec-path=/tmp`, `log --output=/tmp/x`, `fetch`, `push`, `config --global`, `config core.autocrlf true`, `-C /etc status`, `ext::sh -c id` remote, `--upload-pack=x`, NUL in word and path, abs/`..` path, `--contents /etc/passwd`, `--ext-diff`, `cat-file --textconv`, non-oid cat-file, empty) | pass | every one refused, `HOSTILE_ACCEPTED=0` (run.log) |
| Real temp repo through LocalRunner / Repo | pass | `Repo::discover` + head (main), rev-parse, ls-files, ls-tree, check-attr, config --get, blame --porcelain via stdin all ran with code 0 and real output; `fetch` through the runner returns `Refused` without spawning |
| Fence armed on another dir, `LocalRunner::run` status-class call in a decoy repo, `strace -f -e execve` | pass | result `Err(Io("remote path used on the local disk"))`; strace.log holds only the harness's own execve, no git execve |
Artifacts: qa-artifacts/R9/qc/{run.log,strace.log,src/main.rs}. Temp dirs under /tmp removed. No file added or edited in any project tree (git status of the worktree unchanged by QC).
Observation (not a defect): `rev-parse` accepts `--short`/`--verify` etc. in any order and combination; harmless since all are read-only words.

## Rule check R9
| Rule | Status | Evidence |
|---|---|---|
| AC-R12 (seam part) | pass | tests/exec.rs 5 ok; real repo reads answer through LocalRunner/Repo |
| SEC-R22 | pass | 24/24 hostile argv refused; runner refuses before spawn |
| SEC-R8 | pass | fence.rs 5 ok; strace: no git execve with fence armed on another dir |
| BASE-5/10 | pass | heavy commands via run-heavy.sh |
| BASE-14 | pass | no polling |
| BASE-15 | pass | stopped nothing |
| BASE-17 | pass | no DB/app data; temp dirs removed |
| BASE-18 | pass | no agents |
| BASE-19 | pass | results recorded as checked |
| BASE-50 | pass | no project file touched; harness only under $TEAM_WS/qa-artifacts |

## QC R8
Verdict: QC_FAIL R8. Engines: cargo test (via run-heavy.sh), a scratch Rust harness plus `strace -f`. No browser (no UI). Tree `/home/rainy/DEV/vr-ide/.claude/worktrees/agent-acac31ed0a7b0fd3f` (uncommitted R8).

Tests (log `qa-artifacts/R8/qc/tests.log`):
- `cargo test -p vr-fs --features test-util`: lib 70 passed / 1 ignored, fence 7, place 5, racing_writer 2. EXIT 0.
- `cargo test -p vr-search`: lib 43 / 1 ignored, fence 6, racing_writer 2. EXIT 0.
- `cargo test -p vr-core`: lib 170 / 2 ignored, fence 13. EXIT 0.
- AC-R6 and AC-R7 are exercised by the conformance suite on LocalFs inside the vr-fs lib run (70 passed); no extra check added.

Scratch harness (outside the tree: `qa-artifacts/R8/qc/`, `src/main.rs`, binary `target/debug/r8qc`). It arms the fence on `allowed/`, then drives each zone with create_file/create_dir, rename, copy (both ways), move_to, FakeTrash and LocalFs.delete, LocalFs.save_doc(As), open_doc, children, search_project/search_roots, plan_replace/plan_replace_roots + apply_replace, and the four safe_replace functions. Zones: `decoy/` (outside), `allowed/link` (symlink inside allowed -> decoy), `allowed/work` (allowed). Output `run.out`, strace `strace.log` (`-f -e trace=openat,rename,renameat2,unlink,unlinkat,mkdir,mkdirat,linkat,open,creat,symlinkat,rmdir`), decoy before/after snapshots `decoy_{before,after}.{txt,sha}`.

| Zone | Result |
|---|---|
| decoy (direct path), 18 ops | 18/18 refused. strace: 0 lines mention the decoy path. Decoy unchanged for this zone. |
| allowed/work (inside allowed), 19 ops | 19/19 succeed (create, rename, copy, move, trash, save, search 5 matches, replace plan+apply, 4 safe_replace functions). |
| allowed/link (symlink to decoy), 18 ops | 12 refused, 6 NOT refused (below). |

Defects (all reproduce with `r8qc <base>`, fence armed on `<base>/allowed`, `<base>/allowed/link` -> `<base>/decoy`):
1. D46 gap, major: `safe_replace::replace_if_unchanged`, `create_if_absent`, `exchange_files`, `rename_noreplace` return Ok and write into the decoy through the link. `fence_both` (`crates/vr-core/src/safe_replace.rs:315`) is lexical only (`fence::check`), so a link inside an allowed dir leads out. strace: `renameat2(".../allowed/s1.tmp", ".../allowed/link/d.txt", RENAME_EXCHANGE) = 0`, `renameat2(s2.tmp, link/sr_new.txt, RENAME_NOREPLACE) = 0`, same for `s3`, `s4`. Decoy after: `d.txt` content changed (sha differs), new `sr_new.txt`, `rn_new.txt`. Expected: refused, 0 writes. The vr-core test `safe_replace_write_functions_refuse_decoy_targets` only uses direct decoy paths, so it does not catch this.
2. Document write/open through a link, major: `LocalFs.save_doc(SaveHow::As(allowed/link/saved_as.txt))` returns Ok and creates `decoy/saved_as.txt` (strace: `openat(".../allowed/link/.vr-ide-save-*.tmp", O_WRONLY|O_CREAT|O_EXCL)`, `renameat2(..., ".../allowed/link/saved_as.txt", RENAME_NOREPLACE) = 0`). `LocalFs.open_doc(allowed/link/a.txt)` returns Ok (reads the decoy). Root cause is the same lexical `fence::check` in `crates/vr-core/src/document.rs` (lines 123, 734-737, etc., R3 code reached from R8's LocalFs). If the plan makes Document's fence deliberately lexical, vr-fs must resolve before delegating; either way AC-R17 is not met for this path.
3. Project replace plan reads through a link, minor/medium: `plan_replace` / `plan_replace_roots` on root `allowed/link` return previews with no error and open decoy files (strace: `openat(".../allowed/link/a.txt", O_RDONLY)`, `.../link/sub/b.txt`, `.../link/d.txt`, plus `openat(".../allowed/link", O_RDONLY)`). `apply_replace` then refuses, so no write, but the "0 opens on the decoy" criterion fails. `search_project`/`search_roots`/`children` on the link root are refused correctly.

Fence refusals verified correct (also through the link): ops create/rename/copy/move_to, FakeTrash, LocalFs.delete, children, search_project, search_roots, apply_replace.

Decoy after the run: direct-path zone untouched; the changes in `decoy_after.*` are all from defects 1 and 2 (`d.txt` replaced, `saved_as.txt`, `sr_new.txt`, `rn_new.txt` created). No file of the tree was added or edited by QC (`git -C <wt> status` identical to the dev state; no `rel.txt` in the worktree, `crates/vr-fs/` or the repo root). Harness and scratch base (`$scratchpad/r8base`) live outside every project tree.

Suggested proposed test (not added, BASE-50): in `crates/vr-core/tests/fence.rs`, a link `allowed/link -> decoy` and the four safe_replace calls on `allowed/link/..`; in `crates/vr-fs/tests/fence.rs`, `save_doc(As)`/`open_doc` through the link; in `crates/vr-search/tests/fence.rs`, `plan_replace` with root = link.

## Rule check R8
| Rule | Status | Evidence |
|---|---|---|
| AC-R6 | pass | conformance suite on LocalFs, vr-fs lib 70 passed |
| AC-R7 | pass | conformance suite on LocalFs, vr-fs lib 70 passed |
| AC-R17 | fail | defects 1-3 above: writes/opens reach the decoy through a symlink inside an allowed dir (strace.log) |
| D46 | fail | defect 1 (lexical `fence_both`) |
| D47 | pass (not contradicted) | vr-core fence 13 passed; harness did not exercise watch_dirs through a link (dev test covers it) |
| BASE-14 | pass | heavy runs through run-heavy.sh as background tasks, no polling loop |
| BASE-15 | pass | nothing stopped |
| BASE-17 | pass | no database or running app probed; scratch dir outside any tree |
| BASE-19 | pass | results written as checked |
| BASE-50 | pass | no file added/edited in any project tree; harness under `$TEAM_WS/qa-artifacts/R8/qc/` |

QC_FAIL R8

QC R9 post-merge (0f147f8): cargo build --workspace pass, cargo test -p vr-git 88 passed 0 failed (lib 28, exec 5, fence 5, read 14, security 27, worker 9; 1 bench ignored), fmt --check + clippy --workspace -D warnings pass (log qa-artifacts/R9/postmerge.log).

## QC T7
Engine: PTY-driven `vr-ide --tui` (driver qa-artifacts/T7/qc/tui_drive.py, copied from T5) against a fake `claude`/`codex` (qa-artifacts/T7/qc/fakebin/) on a temp HOME/XDG/state dir with two fake accounts (work, personal); CLAUDE_CONFIG_DIR unset in the harness, no real claude or account touched. The fake logs its CLAUDE_CONFIG_DIR and args, and feeds the statusLine helper a usage JSON (the way the code reads usage); `busy` = it prints continuously. Tools: Bash, Read, Write; no browser. Window mode shares `App::handle_mouse` with --tui (dev notes, event_loop.rs:318) and was not driven separately (no display).
Build of the worktree with own target dir: pass. `cargo test -p vr-ide --lib -- ai_switch_tests:: ai_view_tests::`: 58 passed, 0 failed (tests.log).
| Check | Size | Result | Evidence |
|---|---|---|---|
| Two AI tabs (default, work); right-click tab 1 | 120x40 | pass | menu: top `5-hour 33% (resets ..)`, `weekly 16% (resets Nov 30 ..)`; accounts `● default`, `personal  no usage yet`, `work  5h 71% · wk 35%`; then `Rename…`, `Close` (a120/out/menu.txt) |
| Choose `personal` | 120x40 | pass | tab bar `1 claude@personal 12%  2 claude@work 71%` (c120/out/after.txt); fake.log: third start `CFG=.../accounts/personal --settings .. --resume <tab 1 session id>` (resume by id, the D14 step; unit test covers the continue-args path); tab 2 not restarted (only 3 starts total, tab 2's pid untouched); old tab-1 process ended (no leftover fake processes) |
| Choose `work` (same account as tab 2) | 120x40 | pass | labels `1 claude@work`, `2 claude@work·2`, `--resume` start on work (b120) |
| Busy agent asks first | 80x24 | pass | dialog "claude is working; switching ends its run and resumes it on personal." `[Switch] [Cancel]` (e80/out/ask.txt); Esc/Cancel: no new start in fake.log (2 starts only); confirm Switch: tab 1 `claude@personal 12%`, start on personal with `--resume` (f80) |
| Esc closes the menu | 120x40 | pass | g120/out/esc.txt: menu gone, no action, no restart |
| Tool without accounts (codex) | 120x40 | pass | menu: `codex does not report usage`, only `● default`, `Rename…`, `Close`; no other account rows (g120/out/menu.txt) |
| 80x24 layout | 80x24 | pass | tab 1 label is cut to `1` by the narrow bar (existing tab-bar behaviour, tab still hit by the click); menu and ask dialog fit and are readable (e80, f80) |
Artifacts: qa-artifacts/T7/qc/{a120,b120,c120,g120,e80,f80,d80}/out/*.txt, fake.log per scenario, flow.sh, codex.sh, busy80*.sh, build.log, tests.log. Own target dir deleted. Nothing added or edited in any project tree (worktree git status shows only the developer's files).
Observations (not defects): the screen model of the driver garbles lines where a status monitor overwrites text (SGR remnants); the AI panel content itself is clear. AC-12 "window" mouse path not run by hand (no display); covered by `right_click_tab` tests.

## Rule check T7
| Rule | Status | Evidence |
|---|---|---|
| AC-12 | pass | right-click -> choose account restarts tab 1 on its CLAUDE_CONFIG_DIR with resume args, label `claude@personal`, tab 2 untouched, busy asks (--tui; window via shared handler + tests) |
| AC-13 | pass | menu shows both windows, percent, reset times, account usage, codex "does not report usage" |
| BASE-5/10 | pass | build and tests through run-heavy.sh; related modules only |
| BASE-14 | pass | background job, turn ended, no polling |
| BASE-15 | pass | stopped nothing; fake processes ended with their tabs |
| BASE-17 | pass | no database/app data; temp state under qa-artifacts/T7/qc/<scenario> only |
| BASE-18 | pass | no agents |
| BASE-19 | pass | results recorded as checked |
| BASE-50 | pass | no project file touched |

## QC R8 re-check round 1
Verdict: QC_PASS R8 (fix round 1, `check_resolved` in vr-core).
- Harness replayed unchanged (rebuilt against the fixed worktree; fresh base, `qa-artifacts/R8/qc/run2.out`, `strace2.log`): TOTAL_FAIL=0, 57 PASS = 19 per zone. decoy 19/19 refused, allowed/link 19/19 refused (the 6 earlier failures now refused: 4 safe_replace functions, save_doc As + open_doc, plan_replace/plan_replace_roots), allowed/work 19/19 succeed.
- strace (same syscall set): 0 lines mention the decoy path, 0 lines mention `allowed/link`.
- Decoy snapshot (names, types, sizes, mtimes, inodes, sha256) before/after identical (`r2_before.*` vs `r2_after.*`).
- Tests (`tests2.log`, run-heavy.sh, all EXIT 0): vr-fs lib 72 / fence 8 / place 5 / racing_writer 2; vr-search lib 43 / fence 7 / racing_writer 2; vr-core lib 170 / fence 17.
- Worktree git status: only R8 files, no stray file. No file added or edited in any project tree.

Rule check R8 (re-check): AC-R17 pass, D46 pass, AC-R6/AC-R7 pass (conformance in vr-fs lib 72 passed), BASE-14/15/17/19/50 pass.

QC_PASS R8

R8 post-merge (842717c + master merged): PASS. build --workspace ok; vr-core 170+17; vr-fs 72+8+5+2; vr-search 43+7+2; vr-git 28+5+5+14+27+9 (1 ignored); guard (fmt + clippy -D warnings) exit 0. Log qa-artifacts/R8/qc/postmerge.log.

## QC C1
Engines: cargo test (via run-heavy.sh), scratch harness `qa-artifacts/C1/qc/` (path dependency on vr-almanac, own target dir, deleted afterwards), WebFetch/WebSearch for published sources (default client, no custom User-Agent). No browser needed (pure library).
- `cargo test -p vr-almanac`: 14 (almanac.rs) + 10 (lunar.rs) passed, 0 failed.
- Harness: 15 independently chosen dates, output in `qa-artifacts/C1/qc/out.txt`.
- Source A, xemlicham.com day page 2026-11-28 (read): lunar 20/10/2026, day Bính Ngọ, month Kỷ Hợi, year Bính Ngọ, Thanh Long Hoàng Đạo, trực Nguy, Tiểu tuyết, giờ hoàng đạo Tý Sửu Mão Ngọ Thân Dậu. Engine: identical on every field.
- Source A, xemlicham.com 2028-06-25 (leap month): 3/5 nhuận 2028, day Tân Tỵ, month Mậu Ngọ, year Mậu Thân, trực Bế, Hạ chí. Engine: identical. (Site gives hours Sửu Thìn Ngọ Mùi Tuất Hợi; engine hour output for this day not printed by harness, covered by dev test auspicious_hours_for_each_day_branch.)
- Source B, vi.wikipedia "Tết Nguyên Đán": Tết 2026-02-17, 2027-02-06, 2028-01-26, 2033-01-31. Engine: lunar 1/1 on exactly these dates, year can chi Bính Ngọ, Đinh Mùi, Mậu Thân, Quý Sửu.
- 2033 problem: 2033-01-31 = 1/1; 2033-08-25 = 1/8; 2033-11-22 = 1/11; 2033-12-22 = 1/11 nhuận (the known leap 11th month, Đông chí falling in the first month 11). Consistent with known Vietnamese 2033 calendar; not verified against a page for the 08 and leap rows (source limit).
- Known-fact checks (not fetched): 2000-01-01 = 25/11/1999, Mậu Ngọ day (matches well-known value); 1945-09-02 Giáp Tuất day 26/7 Ất Dậu; 1975-04-30 Bính Ngọ day 20/3 Ất Mão; 2100-12-31 = 1/12/2100 (agrees with dev HKO row table).
- Sayings: 20 pseudo-random dates 1900–2199 gave 20 distinct sayings; all 567 sayings scanned: no dashes/quotes/parentheses/names, no U+FFFD, no control chars, no combining marks (all precomposed), no leading/trailing space; deterministic per date.
- Limitation: pre-1968 dates in Vietnamese prints may differ by one day (UTC+8 era), as the dev notes state; not testable against fetchable sources. Trực rule is the solar-term one, baohatinh.vn differs (documented by dev); xemlicham agrees.
- Cleanup: scratch target dir removed; no project-tree file changed by QC.

## Rule check C1
| Rule | Result | Evidence |
|---|---|---|
| BASE-50 no project-tree edits | pass | only files under $TEAM_WS/qa-artifacts/C1/qc |
| BASE-14 no polling | pass | background task, ended turn |
| BASE-15 stop only own tasks | pass | none stopped |
| BASE-17 no data commits | n/a | pure library |
| BASE-18 no agents started | pass | none |
| BASE-19 incremental report | pass | written at end after evidence collected in out.txt |
| Honest sourcing / no UA spoofing | pass | WebFetch default client |

QC_PASS C1

## QC T7 post-merge
Build: worktree agent-aba021e741a8ed6f1, HEAD e4f01c3, status clean.
- master (a9ee530) is NOT an ancestor: worktree lacks the T10 merge (a9ee530, e1197a2, 5f72cf0, 7b6c577, da60ee4, 4c0ab54). Not merged by QC.
- `cargo test -p vr-ide ai`: 370 passed, 0 failed (incl. ai_switch_tests, ai_changes_tests, ai::accounts) -> AC-12, AC-13 hold.
- `cargo test -p vr-ide ui::`: 117 passed, 0 failed, 2 ignored.
- Guard as written: `cargo fmt --all --check` exit 0; clippy --workspace --all-targets -D warnings (run-heavy.sh) exit 0 (only 2 manifest warnings in vr-term, pre-existing, not failures) -> BASE-25 green.
Verdict: QC_PASS (for the e4f01c3 tree; T10 interplay with ui/mod.rs untested until master is merged in).

## QC R5 — QC_PASS (build: master a9ee530 + uncommitted vr-server, debug)
Engines: no browser (terminal helper). Harness: qa-artifacts/R5/qc/h.py (results.txt, strace.log).
| AC / SEC | Status | Evidence |
|---|---|---|
| AC-R3 | n-o (partial) | upload/checksum flow belongs to the client tasks; the helper side (install layout, install-id beside version dir, binary runs from `<inst>/v1/`) ran OK in harness |
| AC-R22 | pass (helper side) | unknown kind, 0x7fffffff len, client-sent s2c kind, Data 70000 all close with exit 0, no panic, stdout holds only marker; log holds no content |
| SEC-R4 | pass | strace -f: no socket/connect/bind/mknod; only a self-pipe (pipe2) |
| SEC-R5 | pass | 5 bad start lines (garbage, bad hex, upper, VRC2, no newline) exit 5, stdout empty; valid line -> first 39 bytes = `\0VRS1 <nonce>\n` |
| SEC-R6 | pass | hostile frames above close; cap 64 -> crate test conn_stream_cap_answers_busy (not driven by me) |
| SEC-R20 | pass | EOF 0.00s, SIGHUP exit 0, 30.0s silence after start and before start line both drop |
| SEC-R26 | pass | log 0600 opt-in only, 1100 KiB log rotated to log.1, symlink log refused (victim intact), Umask 0077, core 0/0, /proc/pid/status owned by root (dumpable 0) |
| SEC-R28 | pass | args exit 2 empty stdout; euid/root refusal via check_ids seam (crate test, not runnable as non-root) |
| SEC-R29 | pass (crate tests) | conn_stream_cap_answers_busy, conn_input_..._overflow green |
## Rule check R5
| Rule | Result | Evidence |
|---|---|---|
| AC-R3 | n-o | helper-side only, see above |
| AC-R22 | pass | harness |
| SEC-R4 | pass | strace.log |
| SEC-R5 | pass | results.txt |
| SEC-R6 | pass | results.txt + crate tests |
| SEC-R20 | pass | results.txt |
| SEC-R26 | pass | results.txt |
| SEC-R28 | pass | args run + check_ids test |
| SEC-R29 | pass | crate tests |
Commands: cargo test -p vr-server -> 22 + 28 passed; clippy -p vr-server --all-targets -D warnings clean (3 manifest unused-dep notes).
Notes: dev test conn_binary_is_hardened_and_holds_no_socket skips its fd check silently (/proc fd unreadable once non-dumpable), so SEC-R4 was proven by strace instead; minor, not a defect. Untrusted install dir (0777): no install-id written (checked). Root/elevated exit codes 3/4 not run live.

### Re-run on 152d99c (master a9ee530 merged in, ancestor confirmed, tree clean before run)
- `cargo test -p vr-ide ai`: 362 passed, 9 failed (insta snapshots, ui::tests::ai_view_tests: ai_empty_state, ai_account_screens, ai_exited_session, ai_hidden_notify, ai_panel_sessions, ai_panel_six_sessions_fit, ai_picker, ai_tab_menu_lists_usage_and_accounts, ai_usage_label_sizes).
- `cargo test -p vr-ide ui::`: 110 passed, 10 failed (the 9 above + ui::tests::render_empty_project).
- `cargo test -p vr-ide welcome`: 31 passed, 0 failed.
- Guard: fmt exit 0, clippy exit 0.
- Cause (one probe, ai_picker): the welcome screen now has T10's "DSK" disk row, which shifts the monitor panel lines the ai snapshots render in 80x24/120x40. Snapshots from T7 and the pre-T10 render_empty_project are stale on the merged tree. Product logic not implicated; snapshots need regenerating once by the developer/leader (COST-15), then re-check. QC deleted the .snap.new files its run generated (git status clean).
Verdict: QC_FAIL (stale snapshots after merge).

## QC T9 — QC_FAIL (build: worktree agent-a935f976bb854678e HEAD 3034f2c + uncommitted T9, binary /tmp/t9-target/debug/vr-ide 14:07, newer than every source)
Engine: `vr-ide --tui --session` in a PTY (qa-artifacts/T9/qc/{d,e,f,g}.sh, run.sh; dumps in qc/<scenario>/out/). Tests: 73 passed (qc/tests.log).
| AC-16 / D31 case | Status | Evidence |
|---|---|---|
| child of open folder asks Replace/Cancel, Cancel default | pass | a/out/ask.txt "…/sub is inside workspace folder p. Replace p with …?" [Replace] [Cancel] |
| Cancel changes nothing | pass | a/out/cancelled.txt, tree.txt (still p) |
| Replace child | pass | b/out/replaced.txt "workspace: replaced p with sub"; in.txt stays open, out.txt closed |
| parent of open folder asks "Replace sub with p?" and Replace swaps | pass | d1/out/ask.txt, after.txt "replaced sub with p"; out.txt opens from p |
| unsaved file that closes: Save all / Discard / Cancel | pass | e1 dialog; e2 Save all (disk "Zx", replaced); e3 Discard (disk "x", recovery copy "Zx" in e3/state/recovery); e4 Cancel (tab stays dirty, no replace) |
| running terminal named, closed on Replace, kept on Cancel | pass | f1 ask "Replacing closes terminal bash."; f1 after Cancel TERM tab still there; f2 Replace: no process with cwd in f2 left |
| AI session in replaced folder | not-run | claude/codex present but no session started; static: dialog lists AI sessions |
| AI picker after Replace | FAIL | g1: f12 panel "Start in p"; after Replace title is p/sub, panel still "Start in p" |
| Save all failure / project-replace refusal paths | not-tested | no test or run (review's second major stands); code guard `replace_allows_switch` read only |
### Rule check
| Rule | Result | Evidence |
|---|---|---|
| AC-16 | fail | all above pass except the AI picker left on the replaced folder (g1/out/after.txt) |
| D31 | pass | texts, Replace/Cancel with Cancel default, files inside new root stay open (b, d1) |
| no unsaved-text loss on Replace | pass | e2 saved, e3 recovery copy, e4 cancel keeps the buffer; refusal path not exercised |
### Defects
1. AC-16 — AI picker keeps the replaced folder. Repro: g.sh g1 (workspace p, f12, `/ws add p/sub`, Replace). Expected: picker dropped or rebuilt for the new roots (as the workspace switch does at app_workspace.rs:817 `self.ai.picker = None`). Actual: still "Start in p". replace_nested_now never touches `app.ai.picker`.
2. Missing tests: Save all path and project-replace refusal (review major).

## QC R7 — QC_PASS (commit fdc5ccf, f7f63f7 + master merge)
| AC | Status | Evidence |
|---|---|---|
| AC-R9 (vr-term part) | pass | attach 13/13; harness qa-artifacts/R7/qc: output shown with colour, input "ls\r" reaches program pipe, resize forwarded to control (60,10,0,0) and grid resized |
| AC-R15 (vr-term part) | pass | harness: control wait -> ConnectionLost, screen kept, write after cut -> Err(Closed), 0 bytes leaked to program |
| SEC-R8 | pass | fence 5/5 (dev red-proof 3 fail without the check) |
### Commands
- cargo test -p vr-term: all binaries ok (31,10,13,3,1,5,1,1,6,22)
- cargo test -p vr-ide terminal: 117 passed, 6 FAILED (snapshots render_* in terminal_tests / terminal_right_tests): diff is the welcome panel gaining a "DSK" row (T10 from master merge), snapshots stale; not R7 (no R7 change to welcome or snapshots). The 3 ConnectionLost arms compile and no test of them fails. Dev's "123 passed" was before master merge. Leader: refresh snapshots in a T10 follow-up.
- insta wrote .snap.new files into the worktree; I removed them (git status clean apart from 04_dev_R7.md).
- Note: resize after ConnectionLost returns Ok (forwarded to control, harmless); kill after cut is a no-op call.

## QC R6 — QC_PASS
Build: worktree agent-afc21ee6dc15573ca, HEAD 5528056 (R6 07efd46 + master). Engine: cargo test + own harness `qa-artifacts/R6/qc/` (crate outside the tree, path dep on vr-remote, `transport::pipe()` + hand-written fake helper; log `qa-artifacts/R6/qc/run.log`). Real helper not used: R5 is in a fix round and not needed for these cases.
- `cargo test -p vr-remote session` (run-heavy): 38 passed, 0 failed.
- Harness, all PASS: ANSI/control banner before marker then connect; 70 KB garbage -> `StartGarbage`, details 4104 bytes, ESC/BEL/U+202E/U+2028 rendered visible, Display has no remote text, transport closed; EOF before marker -> `Ssh` with sanitized tail; no marker -> `Timeout(Starting)` at 15.00 s, transport killed; Welcome wrong proto / wrong server string / trailing space -> `Proto`, exact -> ok; 100 MB frame header -> `Violated(Frame(Oversized))`, later calls fail at once; Ping every 5.0 s, Pong echo keeps it Connected; silence after the last frame -> `Stalled` after 15.0 s, calls fail in 10 us.
- Review minors at runtime: (1) CONFIRMED: `cancel()` then server `Res(Err(Cancelled))` then `recv()` returns `Disconnected` ("not connected") while state is still Connected. (2) CONFIRMED: marker then immediate EOF, and marker then bad bytes, both give `Timeout(Starting)` in 0.00 s (wrong cause and wrong text). Both are cosmetic (error cause), not blocking for R6; fix before R14/R17 adapters rely on them. Also seen: `{:?}` of `StartGarbage` prints the details (review low, CWE-532).
## Rule check R6
| Rule | Result | Evidence |
|---|---|---|
| AC-R13 (session part) | pass | harness: Ping 5 s/Pong echo, Stalled at 15.0 s, fail-fast calls; test `silence_stalls…` |
| AC-R22 (client part) | pass | oversize frame -> Violated, no panic; test `fuzzed_server_bytes_never_panic_and_never_spawn` |
| SEC-R5 | pass | 15.00 s cap + kill; 70 KB garbage -> StartGarbage, memory bounded (details 4 KiB) |
| SEC-R6 | pass | tests `events_data_and_answers_must_fit_the_request`, `a_flood_on_one_stream_is_bounded…` |
| SEC-R7 | pass | wrong proto/server/trailing-space -> Proto; exact ok |
| SEC-R10 | pass | tails show ESC/BEL/NUL/U+202E/U+2028 as visible text, none raw |
| SEC-R26 | pass | Display holds no remote text (harness); Debug leak noted as low |
| SEC-R29 | pass | client caps tested by the crate suite (16 PTY/64 streams/queue caps) |
QC_PASS

## QC R33 (helper download)
Engine: cargo tests (no browser, terminal-only). Worktree agent-a6849dc3114282dc1 (22aea52 + master), no project file changed.
- `cargo test -p vr-remote fetch`: 2 unit + 18 integration pass (2.0 s).
- Independent harness `$TEAM_WS/qa-artifacts/R33/qc/` (own crate, path dep on vr-remote, own fake/real-local curl, 9 tests, all pass):
  - relative / "./" / empty / "." PATH entries never yield curl; mixed PATH takes only the absolute one; release() with relative-only PATH -> NoCurl, fake never ran; non-executable curl not taken.
  - symlink at each of 4 cache levels (vr-ide, server, version id, triple) refused, curl never started, nothing written through the link.
  - base mode 0770/0707/0777/0720 refused with nothing created; 0755/0700 accepted; a 0777 own subfolder is tightened to 0700 and the kept file is 0500.
  - base owned by another uid (/usr, /, /etc as non-root) refused before curl; /usr/vr-ide not created.
  - ~/.curlrc with `insecure` + `proto = "=ftp"`: control run of real curl without --disable exits 1 (rc read); through fetch_with (argv starts with --disable) real curl against closed 127.0.0.1:9 gets to connect, error text fixed ("could not reach the release server"), no URL/curl text.
  - cancel at 600 ms mid-download: Cancelled, triple folder empty, curl pid gone. Hang/timeout, tampered, truncated, oversized: error and folder empty.
  - dev/unlisted hash: fetch_helper and helper_for -> NoHelperBuild, fake curl never ran, no cache folder created.
  - argv: `--disable` first, `--proto =https --proto-redir =https`, no -k/--insecure/sh -c; cwd inside the private folder.
- Notes: the cache base itself may be a symlink by design (accepted, documented); server-release.toml is empty so no real release download exists yet (D39 held), the download path is verified only against fake curl and closed-port real curl.

## Rule check R33
| Rule | Status | Evidence |
|---|---|---|
| AC-R21 | pass | pinned https URL test, size+sha256 before keep, nothing left on bad bytes (suite + harness) |
| SEC-R2 | pass | only table builds; dev hash -> NoHelperBuild, no curl; mismatch/cancel/timeout leave empty folder; symlink/loose/foreign-owner folders refused |
| SEC-R25 | pass | absolute PATH only, argv only, --disable first, https-only incl. redirects (flags + http-redirect test), no shell |
| SEC-R26 | pass | real curl failure yields fixed sentence with no curl/URL text; stderr is null; log has triple/kind only (read from code) |
QC_PASS

## QC R7 post-merge — QC_PASS (master b5b051c, main tree)
- cargo test -p vr-term: all binaries ok (31, 10, 13, 3, 1, 6, 1(+1 ignored), 1, 6, 22), 0 failed
- cargo test -p vr-ide --lib ai: 371 passed, 0 failed
- cargo test -p vr-ide --lib terminal: 117 passed, 6 failed = exactly the 6 known snapshot reds (FR-3); no other failure
- guard: cargo fmt --all --check clean; clippy --workspace --all-targets -D warnings Finished, only unused-dependency manifest warnings (vr-ide, vr-remote, vr-server)
- insta left 6 untracked .snap.new files in the main tree; I removed them (no tracked file changed)

## QC R5 re-check — QC_PASS (fix round 1, fresh debug build)
- `cargo test -p vr-server`: 30 unit + 29 conn passed.
- Harness h.py: 25 PASS; the single FAIL ("dumpable 0 /proc owner") is my harness checking the /proc/<pid> dir instead of /proc/<pid>/status (status is owned by root, verified in d.py in the first round); not a product defect.
- Major 1 (qa-artifacts/R5/qc/w.py, real binary, Write answered early by the stub): after the early `Err(Unsupported)`, Data x3 + End + Ping gives Pong and the helper stays alive.
- Major 2: Write of 16 MiB + 256 x 64 KiB Data frames after the early answer: connection stays, Pong returned. Write size 16 MiB+1 -> `TooLarge{size:16777217,max:16777216}` answered before any Data, connection stays.
- Not drivable from the binary: a slow handler completing a 16 MiB Write (handlers are stubs until R15); covered only by in-process test `conn_large_write_to_a_slow_handler_completes` (green).
- SEC-R4 now also by the new strace test (green) and my own strace run in round 1.
QC_PASS
