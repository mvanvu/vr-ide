# Review S2-17 (+ S2-17b) — SSH tab behaviour

Diff: `git -C .worktrees/s2-17 diff d9437561 4a7e2ed3` (2d2069b4 part 1, 4a7e2ed3 part 2). Mode: code + security + design conformance. No suites run (COST-2).

Tools available: Read, Bash (read-only git/grep/sed), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/places.rs:504 (with commands/cleanup.rs:579-580, ui/mod.rs:104, app.rs:1915-1925) — AC-13 / D-SSH2-36: a click on the Disk Cleanup view lands on the remote program hidden under it
Scenario: Disk Cleanup open, an SSH tab shown in the strip. The user clicks a local explorer row (or focuses the local panel). `active_place()` is now LOCAL, so `cleanup::shown` is true and `ui/mod.rs` draws the cleanup view over the SSH tab. The user clicks a cleanup control in the editor area. `App::handle_mouse` first sets `focus = Editor`, which makes `active_place()` the SSH tab's place through the new arm. `cleanup::handle_mouse` then sees `!shown` and passes the click on. `editor_mouse` gives it to the SSH grid, and `grid_mouse` forwards the press to a program that asked for the mouse (mc, htop, vim `mouse=a`). So the user clicked "Clean all" and a key action ran on the server. The editor area also swaps between cleanup and the SSH tab as the focus moves. Before this diff the Editor arm used `doc_place()`, so the view the user saw and the one that took the click were the same. `cleanup_view_keys_never_act_while_an_ssh_tab_is_shown` only covers Focus::Editor.
Fix: base `cleanup::shown` on what the editor area shows, not on the focus: `app.cleanup_ui.view.is_some() && terminal::shown_editor(app).is_none() && app.active_place().is_local()`. That is one line in cleanup.rs, which no running task owns. Proposed test (BASE-50, not written): the existing setup, f11 to the strip, `app.focus = Focus::Explorer` with the cursor on a local row → `!shown(&app)`, the frame has no "Clean all", and a left click in `layout.editor` leaves `phase == Listed` with no dialog.

[major] crates/vr-ide/src/ui/terminal_view.rs:372-374 — §F / COMPACT: the starting line cuts a long name with no `…`
Scenario: a saved name of up to 64 cells with the vi text `Đang khởi động shell trên {name}…` (26 cells plus the name). At 80×24 in the strip (editor area about 60 cells), any name longer than about 33 cells is cut mid-name by `set_stringn` and the closing `…` is lost. In full screen this happens above about 53 cells. `vi_ssh_texts_fit_80x24` only draws `web-prod`. Every other SSH text has a cut rule: label 16, status row `truncate`/`shorten_left`.
Fix: cut the name before formatting, e.g. `tabs::truncate(&tab.title(), w.saturating_sub(prefix_w + 1))`, or the 16-cell `TAG_WIDTH` cut the label uses. Add a 64-cell-name case to the vi 80×24 test (strip and full screen).

[minor] crates/vr-ide/src/commands/terminal.rs:894 — switching workspace shows `last_tab_closed`
Scenario: `switch_workspace` → `close_sessions` → `close_editor_tabs` now goes through `close_chosen`. Every connection still up shows "web-prod stays connected; Disconnect is in its explorer menu" even though the user closed nothing.
Fix: keep `close_by_id` in `close_editor_tabs`. `close_chosen` is only for the user's own close: the 'x', ctrl+w, the close answer.

[minor] crates/vr-ide/src/places.rs:504-505 + 530 — a gone place leaks into `places.last`
Scenario: an SSH tab outlives its place. `remote/lifecycle.rs:788` `end_place` closes panel tabs only, not editor-strip tabs. On every event `note_active_place` then stores the unfiltered gone id in `places.last`. After the tab closes, with no document, `active_place()` falls back to that gone id. LocalOnly commands (Disk Cleanup, Replace in files) are refused with no SSH place open until the focus moves.
Fix: filter `places.has` in `note_active_place` before storing. Flag for S2-11/S2-19: `end_place` must close the place's SSH tabs (AC-9).

[minor] crates/vr-ide/src/ui/status_bar.rs:181 — the status bar describes the hidden document when the SSH tab is shown but not focused
Scenario: SSH tab in the editor area, focus on the explorer or search panel. The status bar shows `a.txt · Ln 1, Col 1` for a document that is not on screen.
Fix: when `shown_editor(app).is_some()`, use the terminal status (or the workspace label), not `active_doc`.

[minor] crates/vr-ide/src/place_table.rs:21-23 — the `Where::Local` doc does not match `terminal.new` in an SSH tab
Scenario: the doc says "always on this machine", but `terminal.new` with an SSH tab holding the keys opens a server tab (S6-d, by design). The S2-24 sweep reads this table.
Fix: name the SSH-tab exception in the comment.

Notes (not findings): `ssh_conn.term_reconnecting` has the same text as the spec's §I `st_reconnecting`. Check at merge that only one key remains. Panel server tabs from `place_up` are not counted in `MAX_SSH_TABS`. This is a transition (D-SSH2-39 d) and the helper's own cap still applies. Deviations judged acceptable: place.rs/status_bar/terminal_view/editor_view/ssh_dialogs edits (D-SSH2-39 b), /run place-based (39 a), remote_guard spawn_case (39 c), place_audit 2→3, ctrl+n in an SSH tab (S6-d), A8 tag in the search panel (D-SSH2-43), `Spawned::NotConnected(String)`.

## Files read
All 21 changed files, read in the diff: commands/{cleanup_tests,ssh_dialogs,terminal}.rs, i18n/ssh/{en,vi}_tab.toml, links.rs, links_tests.rs, place.rs, place_audit_tests.rs, place_table.rs, places.rs, remote_file_tests.rs, remote_lifecycle_tests.rs, remote_terminal_tests.rs, ui/{editor_view,ssh_view,status_bar,tabs,terminal_view}.rs, tests/remote_guard.rs. terminal_tests.rs: test names and docs read, `vi_ssh_texts_fit_80x24` read in full. Context only: app.rs mouse dispatch, app_workspace.rs close_sessions, cleanup.rs shown/handle_mouse/handle_key, ui/mod.rs, remote/lifecycle.rs end_place, links.rs resolve.

## Rule check S2-17
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-12 | pass | helper PTY env unchanged (`spawn_remote_sized` same `child_env` + `local_env`); no new env or argv |
| SEC-S2-24 | pass | `title()` saved name for editor tabs (terminal.rs:354); status row from `ssh_left` saved fields + ConnState; `Pane::Ssh` `local_of` None → `resolve` URL only, `file://` refused; links test with /etc/passwd |
| SEC-S2-25 | fail | active_place arm correct for keys/f1, but the cleanup view swaps with the focus and a click passes to the SSH program (major 1) |
| SEC-S2-30 | pass | `open_ssh_tab` refuses at `editor_ids(conn).len() >= 16` with `too_many_tabs`; {max} = MAX_SSH_TABS |
| AC-7 | pass | tabs.rs place_tags always tag non-LOCAL; saved name, 16-cell cut; remote_file_tests |
| AC-8 | pass | open_ssh_tab: helper PTY, full screen, keys, saved name; row wiring → S2-19 (D-SSH2-39 d) |
| AC-9 | pass | ctrl+w closes one tab, connection kept, `last_tab_closed`; disconnect-closes-tabs half n-o (S2-11/S2-19; see minor 4) |
| AC-10 | pass | status row reconnecting (n/3) / offline; lost label is the existing one |
| AC-13 | fail | major 1 (click routing under Disk Cleanup); A12 Where::Local + panel_dir correct, remote_guard spawn_case re-pointed |
| REAL / §F | fail | starting line cuts a long name with no `…` (major 2); S6-a/S6-b layout, badge, label markers match |
| USER-5 | pass | no new key; strip status drops the leave hint per S6-d; f11/f1/click way out kept |
| USER-21 | pass | diff grep: only generic names (web-prod, devbox, host.example, example.com) |
| USER-22 | pass | old one-place tag rule and its comments removed; no stub left |
| BASE-16 | pass | reuses `ssh_dialogs::target`, `shorten_left`, `tabs::truncate`, `st_offline` |

CHANGES_REQUESTED

## Re-check fix round 1 (9b63e015)
Diff: `git -C .worktrees/s2-17 diff 4a7e2ed3 9b63e015`, 10 files, all read (code and tests). Test results come from the notes (f1-final.log: lib 1947/0, clippy rc=0, fmt rc=0). Nothing was rerun.

| # | Finding | Status | Evidence |
|---|---|---|---|
| 1 | [major] click on Disk Cleanup reaches the SSH program | fixed | commands/cleanup.rs:581-585: `shown` is false while the editor area shows a non-LOCAL strip tab, whatever has the focus. Drawing, `handle_mouse` and `handle_key` all gate on it, so the view drawn is the one that takes the input. Test `cleanup_view_is_never_drawn_or_clicked_over_an_ssh_tab_in_the_strip` (explorer focus, two clicks, nothing runs); red proof in the notes. |
| 2 | [major] starting line cuts a long name with no `…` | fixed (see new minor B) | ui/terminal_view.rs:374: 16-cell `tabs::truncate`. The vi line is now ≤ 26 + 16 + 1 = 43 cells and fits the 60-cell strip editor area. The 64-cell case is tested in full screen and in the strip. |
| 3 | [minor] `last_tab_closed` on a workspace switch | fixed | commands/terminal.rs:892-897 back to `close_by_id`; test `remote_terminal_a_workspace_switch_closes_ssh_tabs_without_a_notice` |
| 4 | [minor] gone place stored in `places.last` | fixed | places.rs:530-536 keeps `last` only when `places.has`; tested. The `end_place` half stays with S2-19 (AC-9). |
| 5 | [minor] status bar shows the hidden document | fixed | ui/status_bar.rs:190-194: a shown strip terminal without the focus gets the workspace line; test extended (explorer focus, no `a.txt`/`Ln`) |
| 6 | [minor] `Where::Local` comment | fixed | place_table.rs:21-25 now names the local-folder rule and the S6-d `terminal.new` exception |

Side effects the developer names:
- (a) Disk Cleanup run from a local explorer row while an SSH tab is shown opens hidden. This is acceptable under AC-13 / D-SSH2-36: no key or click can reach the server. Opening a document of an SSH place already hides the view the same way (`shown` false, `open` moves the focus to the editor), so this matches existing behaviour. It is still a command whose result the user cannot see, so it is filed as minor A below.
- (b) `staging-databas……` is a visual defect (REAL finish), not a clip. §F asks for a cut with one `…`, so this is filed as minor B below.
- (c) The workspace line while a terminal is shown without the focus is correct. It is the bar's no-document state, describes nothing hidden, and matches the strip-unfocused case of S6-b.

New findings:

[minor] crates/vr-ide/src/commands/cleanup.rs:589-602 — Disk Cleanup opened beside an SSH tab gives no visible result (A)
Scenario: SSH tab shown in the strip, focus on a local explorer row, f1 → Disk Cleanup. The scan starts, the view stays hidden, and the focus moves to the SSH tab. A `c` typed next for "Clean all" goes to the server shell, which is visible, so it is not hidden routing.
Fix (either one): in `open`, when `terminal::shown_editor(app)` is Some, set `app.editor_term = None` so the editor area shows the document and the view. Or refuse with the existing LocalOnly notice text. Both are one or two lines. The user may also keep today's behaviour.

[minor] crates/vr-ide/src/ui/terminal_view.rs:374-375 — double ellipsis in the starting line (B)
Scenario: a name longer than 16 cells reads `Đang khởi động shell trên staging-databas……`. `vi_ssh_texts_fit_80x24` asserts the `……` as expected, which locks the glitch in.
Fix: when the cut name ends in `…`, drop the template's trailing `…` (for example `text.replace("……", "…")` after `tf`), and assert a single `…` in the test.

## Rule check S2-17 (fix round 1)
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-25 | pass | cleanup.rs:581-585 hides the view under any shown SSH tab in every focus; places.rs:530-536 |
| AC-13 | pass | click and key routing under Disk Cleanup fixed and tested; A12 unchanged |
| AC-9 | pass | no notice on a workspace switch (terminal.rs:892); user close still notifies through `close_chosen` |
| REAL / §F | pass | long name cut to 16 cells and fits 80×24 vi; the `……` cosmetic is minor B (not a clip) |
| USER-5 | pass | no key added in this round |
| USER-21 | pass | test data generic (`staging-database-cluster-`, web-prod) |
| USER-22 | pass | no stub or leftover; old comments rewritten |
| BASE-3 / BASE-51 | pass | f1-red.log: 5 tests red before the code; red proof for 1 and 5 restored from backup/f1-fixed, cmp ok (notes) |

APPROVED

## Re-check quick pass 1 (d8d5204e)
No findings.
- A fixed: `cleanup::open` returns with the place notice before `app.focus = Focus::Editor` and before any view or scan when `shown_editor` is a non-local tab. No view is created, so no input can reach the SSH program. The new test sets focus to Explorer (active place local, so the place table lets it by), runs `cleanup.open`, and asserts there is no view and the notice is present. Without the guard the view would open, so it is red without the fix.
- B fixed: the text's trailing `…` is stripped only when the cut name already ends with `…`. An uncut name keeps its one `…`. The test now expects a single `…`.
- Nothing else in the diff.

## Rule check S2-17
| Rule | Result | Note |
|---|---|---|
| AC-13 | pass | Disk Cleanup refused with the notice while an SSH tab is shown |
| SEC-S2-25 | pass | No hidden view, no scan, no input to the remote program |
| BASE-3 | pass | The new test asserts the behavior; the changed assertion matches it |

APPROVED

## Re-check fix round 2 (merge check)
Scope: `git diff 33e27145 HEAD` (9c9cd7f0), crates/vr-ide/tests/remote_guard.rs only.

Answers to the brief:
1. A12 reading is right. 02_ui-spec-ssh2.md l.83-85 says the panel holds local terminals only and a panel terminal starts in the first local workspace folder, else home, never on the connection. commands/terminal.rs: `toggle` -> `show` -> `add_tab`, and `terminal.new` -> `add_tab` -> `panel_dir`, so the remote window starts the shell in home and the mixed window in `L`. All 6 failing cases expected a pre-A12 server shell from `terminal.new`. D-SSH2-39 (c) hands the re-point to S2-17. None of the 6 is a product defect.
2. The allowance (`panel_shell`) lets none of these through on a spy-logged spawn: a non-shell program, a shell with arguments, a shell in any folder but the exact A12 folder (the decoy, a subfolder, the selected server dir, a `CmdArgs::Path` folder), a second shell in the same step (`started` flag; mutant b red in both layouts, f2-red-b.log l.28/44), a shell from a non-`Where::Local` step (`panel_next` is set only by `panel_step`), or leftovers (`panel_now = None` before `leftovers()` and in `finish`). In the mixed window the allowance needs `cwd == local_real` with no arguments, so `names_server_folder` cannot be bypassed. A shell in the server root's local path fails (mutant a2, both tests). The one widening is in the `/proc` branch, see F1.
3. Home-overlap blind spot: acceptable. There, home and the server root are the same path string, so no check based on the cwd can tell them apart. Only a shell in exactly that root is hidden; a server subfolder is still reported. `panel_dir` has no branch that depends on that overlap. The same code runs in the plain sweeps and in the plain/mixed terminal-start tests, where mutant a2 goes red.
4. Session case: still proves it. A remote PTY exists when `save_on_quit` runs, which is the condition that matters. `terminal.folders`, roots, tabs and expanded stay empty, and the server path is absent from session.toml and the recent stores. The restart step runs as a non-panel `step_in` with `terminal.tabs.is_empty()`, so any local spawn on restart is still reported.
5. Low-disk notice: no assertion depends on host free space. The notice queue has no cap (app.rs only pops on dismiss). The refusal check is `contains`. The mark checks search for marks that the low-space text does not carry. `floor_notice` needs LOCAL active, and that happens only in `Local` steps, which expect no refusal.

Findings:

[minor] crates/vr-ide/tests/remote_guard.rs:1553 (`panel_shell(&cwd, &argv, false)`) — the /proc branch allows any number of matching shells
Scenario: in a `Local` step, a product change that also starts a shell by absolute path (`/bin/sh`, no arguments, cwd = A12 folder) bypasses the spy. The `children()` branch compares only the basename with `$SHELL` and never sets or checks `started`, so a second live shell is accepted. Before this round, the remote window reported it (sh is not in ALLOWED_PROGRAMS).
Fix: in the `/proc` branch, accept only `argv == $SHELL` (the spy path, full string), and at most one pid per step (keep the pid in `panel_now`).

[minor] crates/vr-ide/tests/remote_guard.rs:2638-2640 — the "terminal toggle" oracle still says "started on the server"
Scenario: `started("terminal.toggle", "", app)` reads the cumulative `server_spawns()`, so the window's own connect tab already satisfies it. Toggle starts nothing in that window (the panel is not empty). The message claims a server start that A12 forbids, and the check proves nothing about toggle.
Fix: check that toggle added no tab (`tabs.len()` unchanged) and the panel is shown, or rename the check to "the place's terminal".

Guard oracle change: AGREED — every defect class the guard was added for is still caught: a non-allowed local program for a remote place, a shell in a server path taken as local (plain + mixed, a2), a second spy-logged shell (b), a pre-A12 server shell from `terminal.new` (c, through the tab/spawn asserts), a shell from a non-`Local` command, carried-over leftovers, a server folder saved or a spawn on restart. Missed: a second shell by absolute path outside the spy (F1, minor), and a shell in exactly the server root in the home-overlap layout, which the plain layout covers.

## Files read
- crates/vr-ide/tests/remote_guard.rs (diff; alarms, leftovers, step_in, panel_*, spy setup, session_case, save/terminal test)
- crates/vr-ide/src/commands/terminal.rs (toggle, show, add_tab, panel_dir), place_table.rs (Local rows), commands/cleanup.rs (floor_notice), app.rs (notice queue)
- 04_dev_S2-17.md "Fix round 2", 02_ui-spec-ssh2.md l.75-85, decisions.md D-SSH2-39, f2-red-{a2,b,c}.log, f2-guard.log

## Rule check S2-17
| Rule | Result | Note |
|---|---|---|
| AC-13 | pass | Routing still checked by the guard. f2-guard.log: 25 passed, 0 failed. The terminal commands route local per A12. |
| SEC-S2-25 | pass | Only the A12 panel shell is newly allowed (one, `$SHELL`, no args, exact folder). Everything else is still reported. The trap and decoy checks are unchanged. |
| BASE-3 | pass | MERGE-S2-17/guard.log: 6 red before. Mutants a2/b/c are red on both terminal-start tests (f2-red-*.log). |

APPROVED

## Re-check quick pass 2 (27b2b3b9)
Scope: `git diff 9c9cd7f0 27b2b3b9`, crates/vr-ide/tests/remote_guard.rs only.

- F1 fixed. In the `/proc` branch, `panel_shell` now accepts a child only when `argv == $SHELL` (the full spy path) and only one pid per step. A second pid or any other argv falls through to the normal checks: "a local child process" in the remote window, and `names_server_folder` / `ssh_step_may_start` in the mixed window. The spy branch is unchanged (base name, no arguments, once per step). `panel_now` is still reset before `leftovers()` and in `finish`, so the pid does not carry over to the next step. Red proof: qp2-red-f1.log, where an `add_tab` that starts `/bin/sh` fails both terminal-start tests ("a local child process: pid …: /bin/sh"). qp2-guard2.log: 25 passed, 0 failed.
- F2 fixed. The toggle step now waits for the connect tab and asserts two things: the tab count is unchanged, and `terminal.visible` flipped. Both match `toggle` -> `hide`/`show` in commands/terminal.rs. The misleading "started on the server" check is gone.
- Dropping the server-spawn check leaves no new gap. That check read the cumulative `server_spawns()`, which the connect tab already satisfied, so it could never see toggle start a server shell. In this window, a toggle that starts any shell has to add a tab (`add_tab` or `add_placed_tab`), and the new tab-count assert catches that.
- Remaining gap (existed before this round; it is not a regression): no test runs toggle on an empty panel with a remote place active. That is the `show` -> `add_tab` path, covered only because it shares `add_tab` with `terminal.new`, and both `terminal.new` and the A12 lib tests prove that shell is local. A change that pointed `show` at `add_placed_tab` would pass every check, because `alarms` skips server spawns (`on_server`).

[minor] crates/vr-ide/tests/remote_guard.rs — no test runs toggle on an empty panel with a remote place active
Scenario: `show` is changed to start `add_placed_tab` -> ctrl+` with the SSH place active and no panel tab starts a server shell in the panel, which A12 forbids, and every test stays green.
Fix (optional, a later task such as S2-24): add a toggle step to `save_and_terminal_start_mixed` on a window with no panel tab, SSH place active. Assert one tab added, `!is_remote()`, and its shell spawned in `sweep.panel_folder()`. Or add the same check as a lib test next to remote_terminal_tests.rs:735.

Guard oracle change: AGREED. F1 closes the shell-by-absolute-path bypass. F2's oracle now asserts what A12 says toggle does.

## Rule check S2-17
| Rule | Result | Note |
|---|---|---|
| AC-13 | pass | qp2-guard2.log 25/0; terminal commands start local per A12 |
| SEC-S2-25 | pass | Allowance narrowed: the `/proc` branch takes only the exact `$SHELL`, one pid per step |
| BASE-3 | pass | F1 mutant (`/bin/sh` from `add_tab`) red on both terminal-start tests (qp2-red-f1.log) |

APPROVED
