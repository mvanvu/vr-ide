# Review S2-18b (code + security + design QA of the guard texts)

Scope: `git -C .worktrees/s2-18b diff 4ef28d59 ea56dc76` (commands/app.rs, commands/dialog.rs, reload.rs, reload_tests.rs, i18n/ssh/{en,vi}_session.toml).

## Findings

[minor] crates/vr-ide/src/commands/app.rs:117 — quit_work_text repeats terminal::running_message's local-terminal and cleanup sentence (BASE-16)
Scenario: the local count (`running() - remote`), the `terminal.quit_*` plural pick and the `quit.cleanup_running` part now live in two places. A later change to one (a new part, a new count rule) leaves the SSH quit question saying something different from the terminals question.
Fix: in the later row that may edit commands/terminal.rs, give `running_message` a "leave out the server terminals" option, or split out `local_work_parts(app) -> Vec<String>`, and call it from both places.

[minor] crates/vr-ide/src/commands/app.rs:36-52 — the reload question opens before the replace-running refusal
Scenario: a project replace is writing files and saved connections are open → `ide.reload` → the user waits out the guard and picks [Reload] → `request_with` warns `reload.replace_running` and nothing happens. The cleanup refusal is checked before the question, but the replace refusal is not.
Fix: in `reload_ide`, next to the `cleanup::running` check, add `if search::quit_block(app).is_some() { app.warn(app.t("reload.replace_running")); return Ok(()); }` before the question opens (keep the same check in `request_with` too).

[minor] crates/vr-ide/src/reload_tests.rs:1382 — AtExec::look checks masters and locks but not the socket folders
Scenario: if an end path removed the lock but left `cm/<dir>` behind, the reload test would still pass. FakeMaster::end removes the folder, but nothing checks that at exec time.
Fix: in `look`, also record that no control folder of the window is left under `rig.state` (for example, the cm root has no entries), and assert it in both reload tests.

Checked with no finding:
- Exec order. `reload::finish` (reload.rs:533) calls `remote::shutdown` after `result?` and before `drop(app)` and `restart`. In production `event_loop::exit_with` (event_loop.rs:167) has already run it in both TUI and window mode, and the second run finds the `closing` list empty (`wait_closing` uses `mem::take`), so it adds no extra wait. Each wait has a limit: END_ALL_WAIT per closing place, CLOSE_WAIT for stopped connect attempts, CLOSE_WAIT for a stuck supervisor once `window_closing` is set (red proof C). The lock fds are std CLOEXEC files, so the exec cannot keep a lock.
- Open rows. Only `Connected` and `Busy(Reconnecting)` count. Failed rows that still have a place have only `ConnectionLost` tabs (not `running()`), so leaving the server terminals out of `quit_work_text` never hides a running program. No code calls `start_handover`, so there is no SSH place outside the registry.
- One question (D199). Unsaved files plus open connections give one guarded `Quit` question that starts on Cancel. With no unsaved files, [Quit anyway] → `confirm_quit` → `quit_asking(false)` → `quit_allowed` uses up the one-shot flag → quit, with no second question. `/q!` asks about the connections first, then discards without asking about unsaved files (tested). The stuck-replace path re-enters with the SSH question still to ask.
- Guard. `starting_on(last).guarded(0, 500 ms)`: Enter inside 500 ms is dropped, Enter on [Cancel] cancels, each focus move restarts the guard, arrows stop at the ends (ui/dialog.rs:521-558). On the 3-button unsaved question, Discard can only be reached by a focus move, which restarts the guard.
- No direct `app.quit = true` skips the guard (reload.rs:234 and Leave::Quit come after their own question). `/reload` goes through `ide.reload`.
- Texts match S10 word for word in en; the vi texts use the existing `cửa sổ dòng lệnh` / `thoát` / `Thoát luôn` terms; counts are in plain words, including `(no terminals)`.
- Carried leftovers (leader, later row): `remote_term.quit_*` are still used by `running_message`; only the `ask_leave` Leave::Quit branch has no caller (Leave::Quit itself is used at app.rs:274 and lifecycle.rs:684).

## Files read
- diff 4ef28d59..ea56dc76 (all six files)
- commands/app.rs 245-345 (answer_quit, quit_unblocked); commands/terminal.rs 2442-2533 (quit_allowed*, running_message, confirm_quit, answer_quit, shutdown)
- ui/dialog.rs 385-580 (Guard, ConfirmDialog guard/key/mouse)
- reload.rs 155-205 (request_with); event_loop.rs 127-190 (exit_with); main.rs 175-231
- remote/mod.rs 140-175, 290-330, 640-687 (start_handover, add_place, wait_closing, shutdown); ssh_conn/lifecycle.rs 114-132, 205-218, 295-345 (end_conn, disconnect_all, follow_links, state_of); ssh_conn/model.rs 223-291; remote/lifecycle.rs 465-500
- vr-term types.rs 150-157 (TermStatus); i18n/vi.toml quit/terminal keys (grep)
- UI spec F18, guard l.530-550, S10 l.739-765; threat model SEC-S2-21..23; spec AC-12; notes 04_dev_S2-18b.md; user-rules USER-13/21/22

## Rule check S2-18b
| Rule | Status | Evidence |
|---|---|---|
| AC-12 | pass (reload side) | reload ends every connection before the exec (reload.rs:533, reload_execs_only_after_every_master_ended_and_the_lock_is_free); SSH tabs are not handed over by the snapshot (reload.rs:202-205, existing reload_never_hands_over_an_editor_strip_terminal); restore side is S2-18a |
| SEC-S2-22 | pass | finish → remote::shutdown (window_closing, then disconnect_all in SEC-S2-21 order, each wait with a limit) → drop → exec; exit_with ran it first (event_loop.rs:167); stuck supervisor test < 10 s; CLOEXEC lock fds |
| SEC-S2-23 | pass | quit guard names live connections and their tabs (app.rs:89-112), text snapshot in reload_and_quit_guards_name_the_open_connections_and_their_terminals; no guard with zero open connections (test) |
| USER-13 | pass | counts, plural form, default button, guard and end order are decided by code (connections_text, open_guarded, remote::shutdown) |
| EASE | pass | plain-words counts incl. `(no terminals)`; starts on [Cancel]; 500 ms guard restarted on each focus move (ui/dialog.rs:521-558); one question with unsaved files |
| USER-21 | pass | test data box.example / web-prod / dev; no private terms list found (local.md has none) |
| USER-22 | n-a | no old quit/reload text in this task's files is retired; remote_term.quit_* still in use, ask_leave Leave::Quit branch carried by the leader |
| BASE-3 | pass | notes: red proofs A-D (shutdown removed, guard removed, no window_closing, every Busy counted) fail the matching tests; green after |
| BASE-16 | pass (minor note) | reuses ConfirmDialog guard, HOST_KEY_GUARD, remote::shutdown, i18n::pick; quit_work_text partly repeats running_message (finding 1) |

APPROVED

## Re-check quick pass 1

Scope: `git -C .worktrees/s2-18b diff ea56dc76..bb507cb9` (commands/app.rs, reload_tests.rs).

Finding 2: fixed. `reload_ide` (app.rs:41-44) now refuses with `reload.replace_running` when `search::quit_block` is `Some`, after the cleanup refusal and before `connections_text` opens the question. The condition matches the one `request_with` keeps (reload.rs:166), so [Quit anyway] on a stuck replace (`quit_anyway`) and Find jobs still go through. Test `reload_with_a_running_replace_shows_the_refusal_and_no_question` sets up an open connection plus a stuck Apply job and checks for no dialog and the refusal text. Removing the check opens the question, so the test goes red (dev notes, red proof).

Finding 3: fixed, and the assertion is good enough. `AtExec::look` lists the entries of `<state>/cm`. A missing `cm` root counts as empty. The lock files are under `LOCK_DIR` (attempt.rs:530), not `cm`, so held/free locks do not affect it. Both exec tests assert that the list is empty. The mutant that removes only `attempt::remove_cm_dir` stays green because `ControlMaster::remove_socket_dir` (control.rs:280) removes the same folder too. That is two removal paths doing the same job, not a weak test. The assertion checks the result the finding asked about (no per-connection folder left at the exec), and removing both paths turns both tests red, with the leftover folders listed. A test that pins down which path does the removal would test the implementation, not the behavior. The runtime fallback base (`vr-ide-cm`) is not listed. The rig uses `<state>/cm`, as the red mutant shows, so this is not a finding.

No end or exec code changed (reload.rs, remote, ssh_conn untouched). Nothing beyond the two findings was changed.

## Files read
- diff ea56dc76..bb507cb9 (both files)
- commands/app.rs 25-60 at bb507cb9; reload.rs 158-170 (request_with)
- commands/search.rs 2175-2200 (quit_block), 2585-2600 (stuck_job)
- ssh_conn/attempt.rs 520-565 (lock_id, remove_cm_dir); vr-remote ssh/control.rs 160-190, 275-320 (plan, remove_socket_dir, sweep_stale)
- notes 04_dev_S2-18b.md "## Quick pass 1"

## Rule check S2-18b
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | notes: refusal test red with the app.rs check removed; both exec tests red with both folder removals skipped (left folders listed); 40 reload_tests green after, clippy rc 0 |
| scope | pass | only app.rs reload_ide (4 lines) and reload_tests.rs; no end or exec code touched |
| USER-22 | n-a | nothing removed or retired in this round |

APPROVED
