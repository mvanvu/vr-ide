# Review S2-16 — Editor-strip terminal tabs (D1), round 0

Scope: `git -C .worktrees/s2-16 diff 4620af71 d2e6d671` (11 files). Tests, clippy and fmt results are taken from the notes (150 passed, clean). Nothing was rerun.

Walks checked, each once: panel bar, f8 `step`, `running_message`/`running`, `kept_terminals`, reload `capture_commands`, session restore, `reveal` and `fit` walk `tabs` only, so they skip editor tabs. `close_sessions` handles editor tabs once (ids collected first, `close_by_id`), and so do `shutdown` (append), `refresh` and `close_by_id`. Strip `positions`/`hit`/`close_offset`/`render` share one width source, so they line up.

## Findings

[major] crates/vr-ide/src/commands/terminal.rs:278 (open_editor_tab), :229-249 (foreground_name/foreground_pgid) — SEC-S2-24: an editor tab is still a LOCAL place, so the server PTY is looked up on the local disk
Scenario: `TermTab::started` sets `place = PlaceId::LOCAL`, and `open_editor_tab` never changes it, so `is_remote()` is false for every SSH tab. When S2-17 passes the helper-PTY `Terminal` (control backend) to `open_editor_term`, `foreground_pgid()` returns the server's pgid. `ask_close` (ctrl+w or 'x' while a program runs) then reads the local `/proc/<server pgid>/comm` and names an unrelated local process in "Close terminal?". The paste path got a one-off patch (`tab.is_remote() || tab.conn().is_some()`, :1938) but these lookups did not. SEC-S2-24 says SEC-R19/R20/R21 hold for editor-placed tabs. The API this task ships (`open_editor_term` has no place argument) makes S2-17 inherit the bug.
Fix: `is_remote()` returns `!self.place.is_local() || matches!(self.placement, Placement::Editor(_))`, and drop the paste special case. Alternatively, `open_editor_tab` takes the connection's `PlaceId` and sets `tab.place`. Test: an editor tab is `is_remote()`, and `foreground_name()`/`foreground_pgid()` are `None`.

[major] crates/vr-ide/src/commands/terminal.rs:356 (editor_mouse); ui/status_bar.rs:179 (unchanged `has_focus`) — REAL-12: two S6-b/S6-d items are missing and have no owner
Scenario 1: the SSH tab has the keys in the strip (not full screen). A drag selects nothing, ctrl+shift+c then says nothing is selected, and mc/htop clicks are not forwarded. S6-d says "mouse … as in any terminal".
Scenario 2: the status bar keeps showing the hidden document's editor status. S6-b says "today's focused-terminal status".
The notes defer both to S2-17, but S2-17's board row lists neither, so nothing tracks them.
Fix: route `editor_mouse` through the `handle_mouse` grid code with `Slot::Editor(k)` (selection, captured, `forward_mouse`), and make the status bar use `key_slot`/`focus_slot`. Or the leader adds both items to S2-17's row before approving.

[minor] crates/vr-ide/src/app.rs:1678 vs :1696 — Disk Cleanup over a shown SSH tab: the mouse and paste go to Cleanup, but keys go to the hidden remote shell
Scenario: Cleanup is open, then the user clicks an SSH tab. Before S2-17 changes `active_place`, `cleanup::shown` stays true, so Cleanup covers the grid while typed keys (Enter included) run in the remote shell. This is latent: no SSH tab opens until S2-17, and SEC-S2-25 there makes `shown` false.
Fix: return false from `cleanup::shown` while `terminal::shown_editor(app)` is set, or close the view in `show_editor_tab`.

[minor] crates/vr-ide/src/commands/terminal.rs:943-955 (take_tab → hide) — closing the last panel tab ends an SSH tab's full screen
Scenario: the SSH tab is full screen and the panel's last tab is closed (a remote place walk, or `close_by_id` from S2-11). `hide()` calls `end_full()`, and the SSH tab drops out of full screen.
Fix: in `take_tab`, keep `full`/`full_editor` when `full_editor.is_some()`; only clear panel visibility.

[minor] crates/vr-ide/src/commands/terminal.rs:921, :927 — `DialogAction::CloseTerminal(pid)` now carries a value nobody reads, and the target lives in the mutable `asked_close` field
Fix: change it to `DialogAction::CloseTerminal(TermId)` and drop `asked_close`. That removes the dead pid and any chance of stale state.

[minor] crates/vr-ide/src/terminal_tests.rs (strip_labels_hit_and_close_line_up_with_long_names) — only ASCII names are tested. The brief's position failure case also covers wide names.
Fix: add a case with a CJK name longer than 16 cells (for example `"生产服务器-客户门户-主机"`) and assert the cut is ≤ 16 cells, the `x` cell and `hit_part` at x and x−1. Also, the notes' "Failure cases" heading still says "none written yet".

## Files read
- crates/vr-ide/src/commands/terminal.rs (diff; handle_key, toggle, toggle_full, leave_full, reveal, hide, close_tab/take_tab, refresh, ask_close, foreground_name, is_remote, running_message)
- crates/vr-ide/src/app.rs (diff; route_key 1621-1729, set_active/close_doc, mouse 1855-1940, open paths 935-950)
- crates/vr-ide/src/ui/{tabs.rs, editor_view.rs, ssh_view.rs, terminal_view.rs, mod.rs render} (diff + render paths)
- crates/vr-ide/src/{commands/tab.rs, app_workspace.rs, commands/cleanup.rs shown/handle_key, commands/dialog.rs CloseTerminal, reload.rs capture_commands, session.rs 530-555, commands/file.rs/place_jobs.rs/slash.rs doc push sites}
- crates/vr-term/src/terminal.rs 479-507; crates/vr-config/defaults/keymap.toml `[terminal]`
- terminal_tests.rs, terminal_full_tests.rs, reload_tests.rs (diff)
- 04_dev_S2-16.md, _briefs/S2-16.txt, 02_ui-spec-ssh2.md 592-663, board rows S2-16/S2-17, plan D1 lines, SEC-S2-24, SEC-R20/R21, AC-8, user-rules USER-5/21/22

## Rule check S2-16
| Rule | Result | Evidence |
|---|---|---|
| AC-8 | pass (S2-16 part) | open_editor_tab opens the tab full screen with the keys, titled from the saved name (terminal.rs:278, title() :92); the test an_ssh_tab_opens_full_screen_and_f11_moves_it_to_the_strip_with_the_keys. The row's "New terminal" belongs to S2-13/S2-17 |
| SEC-S2-24 | fail | No leak: kept_terminals/session/reload skip editor tabs (reload_never_hands_over_an_editor_strip_terminal, an_editor_strip_terminal_is_skipped_by_every_panel_walk); title and status row use the saved name; links are skipped for editor tabs (terminal.rs:838, ssh_view None hover). Fail: R21-type local `/proc` lookups for the server PTY (finding 1) |
| USER-5 | pass | No key or keymap change; f9/f11/ctrl+`/ctrl+w reuse existing commands; tests f9_steps…, ctrl_backtick… |
| REAL | fail | S6-b/S6-d strip-view mouse and status bar are missing with no owner (finding 2); the label ` >_ name (2) x`, dim `>_` and tab styles match S6-b/c (tabs.rs term_label) |
| EASE | pass | Ways out without a new key work: f11 to the strip, f9 from the explorer, clicking a doc tab (a_strip_click…, f9_steps…) |
| USER-21 | pass | Only placeholders (web-prod, customer-portal-production, db, host.example); local.md has no Private terms section; grep of the added lines found nothing |
| USER-22 | n-a | No removal in this task |

CHANGES_REQUESTED

## Re-check fix round 1 (a02c28c8)

Scope: `git diff d2e6d671 a02c28c8` (7 files), worktree HEAD = a02c28c8. Test, clippy and fmt results are taken from the notes and not rerun: related set 154 passed; full lib 1733 passed, 2 failed. Neither failure comes from this round. `place_audit_tests` covers files this round did not touch, and master's a5f6466b marks them. The `remote_file_link_prompt_vi_80x24` snapshot is a panel tab's shell output, which master fixed in 5c6ccead. That commit is not an ancestor of a02c28c8, so the snapshot comes back right on the merge.

### Round-0 findings
- Major 1, SEC-S2-24: **fixed**. `is_remote()` is true for every `Placement::Editor` tab (terminal.rs:210), so `foreground_name`/`foreground_pgid` (:234, :247) return `None` before any `/proc` read. `open_editor_tab`/`open_editor_term` now take the connection's `PlaceId` and set `tab.place` (:633). The paste special case is gone (:1951). `reload::foreground_command` uses `!tab.is_remote()` (reload.rs:270). `ask_close` (:906-929) falls back to "A program". The test `an_ssh_tab_never_reads_this_machine_for_its_program` covers this with a real local `cat` and runs once with the server place and once with LOCAL; the notes show it red under mutations A and B. Other `is_remote` and place users (session.rs:1034, links.rs:456, lifecycle.rs:507/509, remote/mod.rs:530, running_message) walk panel tabs only, so the new `tab.place` value changes nothing there.
- Major 2 (mouse/status) and the Disk Cleanup minor: out of scope. D-SSH2-36 is in decisions.md:620, and S2-17's board row lists all three, so they now have an owner.
- Minor, full screen ends when the panel's last tab closes: **fixed** (terminal.rs:961-970). The editor full screen is kept and restored after `hide()`. `full_from = (false, Editor)` matches what both editor entry points set (:641, :1691), and `hide()` does not move the keys because focus is Editor. Test: `closing_the_panels_last_tab_keeps_an_ssh_tab_full_screen`.
- Minor, dead pid in `CloseTerminal`: **fixed**. It is now `CloseTerminal(TermId)` (dialog.rs:119, :220), `asked_close` is gone, and `answer_close(app, id)` calls `close_by_id`, which does nothing if the tab is already gone (terminal.rs:933-936). Three tests now match on the id.
- Minor, no wide-name position test: **fixed**. `strip_labels_hit_and_close_line_up_with_wide_names` checks the CJK cut at 16, the emoji cut at 15 and `(2)`, plus the widths, start and previous-cell hits, the `x` cell, and `hit_part` at x and x−1.
- Minor, stale notes heading: **fixed**. The notes' Failure cases section has been rewritten with the real test names.

### qc sliver change (ui/tabs.rs:189-229)
No regression found in the document strip. A non-shown entry cut to fewer than 4 cells now ends the bar, and later entries would be further right anyway. The shown entry can never be the sliver: the `first` loop keeps the entries from `first` through the active one within the width unless `first == active`, and then it starts at x = 0. `hit`, `close_offset` and `render` all read `positions`, and the only production caller is the mouse at app.rs:1920, so all of them follow the change. The full lib run covers the document-strip tests that depend on `positions`, and they pass: `a_tab_scrolled_by_the_first_press_still_takes_the_second` (its last entry is cut to 32 cells, well above 4) and `the_active_tab_x_stays_reachable_when_the_bar_overflows` at widths 40, 80 and 120. The only visible change is that 1–3 blank cells replace an unreadable sliver, which is what qc asked for.

### New findings
None.

## Files read (re-check)
- Round diff of commands/{terminal.rs, dialog.rs}, reload.rs, reload_tests.rs, terminal_tests.rs, terminal_full_tests.rs, ui/tabs.rs
- commands/terminal.rs: is_remote/foreground_* 201-252, open_editor_tab 622-645, ask_close/answer_close 906-936, take_tab 945-975, hide 1203-1216, full_screen/sync_full/toggle_full/leave_full 1648-1727, running_message 2474-2490
- Callers of is_remote/place(): session.rs:1034, links.rs:456, remote/lifecycle.rs:500-520, remote/mod.rs:530, app_workspace.rs:525-540
- workspace_ui_tests.rs 1060-1215 (document-strip tests that use positions)
- 04_dev_S2-16.md "Fix round 1" onward; decisions.md D-SSH2-36; 02_tasks-ssh2.md S2-17 row

## Rule check S2-16 (round 1)
| Rule | Result | Evidence |
|---|---|---|
| AC-8 | pass | The SSH tab opens full screen with the keys, titled from the saved name, and its full screen now survives the panel's last tab closing (closing_the_panels_last_tab_keeps_an_ssh_tab_full_screen) |
| SEC-S2-24 | pass | Editor-strip tabs are `is_remote()` whatever place they are given, and the opener carries the connection's place. No local `/proc` read for the close question, foreground program or reload; the paste cap applies (an_ssh_tab_never_reads_this_machine_for_its_program, red under mutations A and B) |
| REAL | pass (S2-16 scope) | S6-b/c cut and hit positions are tested with wide names; no 1–3 cell sliver at 60 columns (a_strip_entry_cut_to_a_sliver_at_60_columns_is_left_out). Strip mouse and status bar are owned by S2-17 per D-SSH2-36 |
| USER-5 | pass | No key or keymap change this round |

APPROVED
