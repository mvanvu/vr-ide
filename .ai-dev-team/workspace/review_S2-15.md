# Review S2-15 — round 0 (commit 5bc87a6b, diff dd97aeef..5bc87a6b)

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/app.rs:1557 (open_dialog) with crates/vr-ide/src/commands/ssh_dialogs.rs:237 (show): another dialog replaces an open SSH dialog, and that dialog then gives no answer
Scenario: S4 (or S9) is open. A deferred remote-file job ends, and `place_jobs::drain` runs from `App::tick`. Its `defer` closure calls `ask_change` (place_jobs.rs:975 → 1051 `open_dialog`) or the replace question (place_jobs.rs:1107). Neither checks `app.dialog.is_none()`. `App::open_dialog` overwrites `self.dialog`, so the `DialogAction::Ssh` dialog is dropped without going through `ssh_dialogs::answer`/`timed_out`. As a result:
- No `Answer::HostKey`/`Answer::Secret` is given, so the module's own rule ("every answer, Esc, Cancel, timeout, replaced gives exactly one Answer") breaks.
- The 120 s timeout and the `hk_timeout` notice are lost with the widget.
- The attempt hangs until `UP_DEADLINE` (300 s on team/s2-10b) and then fails for the wrong reason.
- `is_asking` returns false while ssh is still waiting.
The brief lists this failure case ("one hidden behind another dialog"). The notes cover only the other direction (an SSH dialog that arrives behind an open dialog).
Fix: in `App::open_dialog` (one more seam line, leader's call), when the current dialog's action is `DialogAction::Ssh`, pass it to a new `ssh_dialogs::hold(app, Dialog)`. That function puts it at the front of `State.waiting`, keeping its timeout; `open_waiting` already restarts the guard. Test: open S4, `app.open_dialog(other)`, close other, `dialog::tick` → S4 is back on [Cancel], and at t0+121 s exactly one `HostKey{accept:false}` plus `hk_timeout`.

[minor] crates/vr-ide/src/commands/dialog.rs:300 (tick) — an S4 waiting behind another dialog is never ticked
Scenario: S4 waits behind a dialog that the user leaves open for more than 120 s. The askpass stays blocked past the S4 timeout. Past 300 s the attempt ends by its deadline, and S4 then opens for an attempt that has already ended.
Fix: in `tick`, also call `tick(now)` on each waiting `Confirm` widget. For a due one, remove it and call `ssh_dialogs::timed_out`.

[minor] crates/vr-ide/src/commands/ssh_dialogs.rs:213-284 — there is no way to withdraw an SSH dialog when its attempt ends
Scenario: ssh exits, the attempt deadline passes, or the user disconnects while S4/S9 is open or waiting. The dialog stays, and an Accept or a typed secret then goes to an attempt that has ended. S2-19 would have to edit `app.dialog`/private `State` directly.
Fix: add `pub fn withdraw(app, id, attempt)`. It closes the open or waiting ask of that attempt without an answer (the dropped widget zeroizes the secret). Note this for S2-19.

[minor] crates/vr-ide/src/commands/ssh_dialogs.rs:362 and :520 — REAL-12 layout differs from the S4/S5 wireframes
Scenario:
- S4: the key hint "Left, then Enter: Accept · Enter or Esc: Cancel" is drawn as the `note`. That puts it right under "No answer in 2 minutes…" and above the blank row and the buttons. The spec puts it under [Accept] [Cancel].
- S5: the `ssh said:` line follows the `ssh-keygen -R` line with no blank row, in `theme.note`. The spec wants a blank row and `theme.dim`.
Fix (cost for the user to decide):
- (a) Add a `footer: Option<String>` row after the buttons, and a `note_style`, to `ConfirmDialog` (ui/dialog.rs, the S2-12 widget; about 15 lines plus a render test), then use them here.
- (b) Accept the deviation and update the UI spec wireframes.
A blank row before the note costs one `\n` in the body.

[minor] crates/vr-ide/src/i18n/ssh/vi_dialogs.toml:72-80 — the vi wording is not consistent within the feature
Scenario: the moved clean-up notices use "xoá" and "chương trình trợ giúp". The new keys in the same file (rm_ask, rm_helper, rm_helper_stays) use "xóa" and "Trình trợ giúp". The same action and object appear in two forms in one Remove flow.
Fix: use "xóa" and "trình trợ giúp" in rm_recovery_*, rm_helper_*.

## Deviations judged
- Files outside the board row: remote/lifecycle.rs, remote/forget.rs and their tests. Accepted: they are callers of the re-keyed keys and the D-SSH2-17 → F11 change; the diff is limited to that.
- rleave.unsaved_* kept: accepted. counts_text still uses them for the window-close question, so USER-22 does not apply. No rforget.* or rleave.disconnect_title/ask is left in the tree (git grep).
- rm_helper_stays_notice: accepted. It avoids clashing with the S7 line rm_helper_stays.
- note_text uses direct `i18n::tf` calls: accepted.
- The copy-refused flag is read only for SSH dialogs: accepted; other owners read it themselves.
- A tab whose foreground cannot be read counts as running a program: accepted, because it errs toward asking. Remote tabs report the shell through the helper control, and `close_place_disconnects_place_only` shows the shells-only case asks nothing.
- A place's Disconnect names the place by its target, and running-tab names come from `TermTab::title()` (sanitized, cut to 16 cells): accepted as temporary. The S2-17 row ("title/status from saved fields only") and S2-19 carry the real fix.

## Files read
- crates/vr-ide/src/commands/ssh_dialogs.rs (whole)
- crates/vr-ide/src/commands/dialog.rs (diff)
- crates/vr-ide/src/app.rs (diff; open_dialog, answer_dialog, route_key around line 1620)
- crates/vr-ide/src/ssh_conn/mod.rs, lib.rs (diff)
- crates/vr-ide/src/remote/lifecycle.rs (diff; ask_not_same, answer_leave, counts)
- crates/vr-ide/src/remote/forget.rs (diff)
- crates/vr-ide/src/remote_lifecycle_tests.rs (diff)
- crates/vr-ide/src/ssh_dialogs_tests.rs (fixtures, S4 waiting/replace, 80x24 test, test list)
- crates/vr-ide/src/i18n/ssh/{en,vi}_dialogs.toml; i18n/en.toml (diff)
- crates/vr-ide/src/ui/dialog.rs (Guard, ConfirmDialog builders, handle_key_at, handle_mouse_at, tick, draw of note)
- crates/vr-ide/src/ui/safe_text.rs (sanitize)
- crates/vr-ide/src/ssh/mod.rs (host_name_ok, v6_ok)
- crates/vr-ide/src/ssh_conn/model.rs (Secret, AskWhy)
- crates/vr-ide/src/commands/terminal.rs (shell_in_foreground, title); crates/vr-term/src/terminal.rs (shell_in_foreground)
- crates/vr-ide/src/place_jobs.rs (open_dialog callers around lines 680, 975, 1040, 1100, 1430)
- crates/vr-ide/src/event_loop.rs (poll_interval)
- team/s2-10b attempt.rs/askpass.rs (grep: deadlines)
- $TEAM_WS/04_dev_S2-15.md, 02_tasks-ssh2.md rows S2-15/S2-17, 02_ui-spec-ssh2.md 110-120, 519-591, 664-766, 950-968, 02_threat-model-ssh2.md SEC-S2-6/8/10/17/18/20, 01_spec-ssh2.md AC-3..AC-11, decisions.md D-SSH2-17, user-rules.md USER-13

## Rule check S2-15
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | S9 ask-once part: ask_secret ssh_dialogs.rs:715 with session/run/locked/keyring lines; test ask_once_names_the_target_and_where_the_secret_is_kept |
| AC-4 | pass | ask_host_key :317 shows the saved host and port, the parsed type and fingerprint, [Accept] [Cancel]; Cancel → accept:false |
| AC-5 | pass | show_details :480 HostKeyChanged: [Copy Command] [Close] only; hint text never run |
| AC-9 | pass | Dialog part: S8 asks only for unsaved files or a non-shell program (lifecycle.rs leave_facts/ask_disconnect_place); the end order belongs to S2-11 |
| AC-11 | pass | Dialog part: ask_remove :638 names the secret, recovery copies, the helper and ~/.ssh; the delete belongs to S2-11 |
| SEC-S2-6 | pass | ask_locked text matches the threat-model exception (kept for this connection in this run) |
| SEC-S2-8 | pass | PromptDialog::secret; take_secret moves the value; Esc → secret None and the widget is dropped (zeroize); copy refused with a notice (dialog.rs handle_key); Secret Debug is redacted |
| SEC-S2-10 | pass | Dialog part: rm_ask names the stored secret; Note::SecretNotDeleted with sanitized error |
| SEC-S2-17 | pass | Starts on Cancel (:359), guard of 500 ms that restarts on each focus move, Enter on the start button never accepts (ui/dialog.rs:521), 120 s timeout through App::tick, no dialog for an automatic attempt or an unparsed prompt (strict key_type_ok/fingerprint_ok). The timeout path of a replaced dialog is in finding 1 (trust not affected) |
| SEC-S2-18 | pass | No accept button; keygen_command/checked_hint accept only validated host_name_ok/v6_ok and a port, quoted; otherwise the saved host is used |
| SEC-S2-20 | pass | ssh_said :380: newlines and tabs become spaces, sanitize, last ≤ 512 bytes, one line labelled "ssh said:"; ssh text never reaches a notice |
| USER-13 | pass | S4/S7/S8 start on [Cancel]; no single Enter or Esc accepts a key or deletes; code decides dialog or no dialog (LeaveFacts::needs_dialog) |
| REAL | fail (minor) | REAL-12: S4 key-hint position and S5 ssh-said spacing and colour (finding 4) |
| EASE | pass | S8 asks only when needed; Details stays open after Copy; S4 fingerprint wraps by characters, never cut (test) |
| USER-21 | pass | Diff fixtures use web-prod, host.example, bob@h only |
| USER-22 | pass | rforget.* and rleave.disconnect_title/ask fully removed; no stubs or old-name lists |

CHANGES_REQUESTED

## Re-check fix 1 (e2fa3122)

Scope: `git diff 5bc87a6b e2fa3122` (8 files) only.

### Status of round 0 findings
- [major] SSH dialog overwritten by another dialog: FIXED. `App::open_dialog` app.rs:1558 calls `ssh_dialogs::hold` (the one D-SSH2-35 seam line). `hold` (ssh_dialogs.rs:289) moves the `DialogAction::Ssh` dialog to the front of `waiting`. The widget is moved, not cloned, so it keeps its `Timeout.at` from the ask, the typed `Zeroizing` secret and the answer path. Every other place that takes `app.dialog` gives the dialog an answer first (answer_dialog, request_quit, dialog::tick). The SSH re-open paths (`answer` with an empty secret, Details Copy, `open_waiting`) run with `app.dialog == None`, so `hold` does nothing there and cannot duplicate a dialog. `open_waiting` now runs `starting_on(g.start()).guarded(.., now)`: the dialog comes back on [Cancel] even if the user had moved to [Accept], and the 500 ms guard starts again. A pending Enter can only Cancel it. Tests: another_dialog_over_the_host_key_dialog_* (back on [Cancel], Left at +100 ms ignored, Cancel at t0+121 s with hk_timeout, one answer) and another_dialog_over_the_secret_dialog_* (typed text kept, one Secret answer). Recorded mutation: without the hold line both tests fail. The test that checks [Cancel] would also fail with the old order of `guarded`/`starting_on`.
- [minor] waiting S4 never ticked: FIXED. `tick_waiting` (ssh_dialogs.rs:304) runs before `open_waiting`. `ConfirmDialog::tick` takes the timeout, so it answers only once. The due entry is removed by `retain_mut`, then `timed_out` runs once. A Prompt never comes due. Test a_waiting_host_key_dialog_ages_*: one answer, the notice, the other dialog stays, nothing opens later. Recorded mutation: fails without the tick_waiting line.
- [minor] no withdraw: FIXED. `withdraw` (ssh_dialogs.rs:322) matches only HostKey/Secret of that id and attempt, open or waiting. It gives no answer, and the dropped widget wipes the secret (`Zeroizing<Vec<u8>>`, capacity reserved up front, so no copy is left behind by a realloc). Test withdraw_closes_the_ask_*: other attempt → false, no answers, Details not withdrawn. The test fails without the change because the function did not exist.
- [minor] REAL-12 S4/S5 layout: FIXED (D-SSH2-34 a). The `footer` row sits under the buttons in dim; it counts toward the width and stays visible on a short screen (`room` subtracts it). `note_dim` added. The S5 body ends with `\n` before the dim `ssh said:` line. Tests: footer_is_a_dim_row_*, host_key_hint_is_the_dim_row_under_the_buttons, ssh_said_follows_a_blank_row_* (en+vi, 80x24 with no scroll cue).
- [minor] vi wording: FIXED. rm_recovery_* and rm_helper_* now use "xóa" and "trình trợ giúp". The remote_forget_tests expectation was updated.
- qc minor S10 at 60 cols: FIXED for `note_text` (D-SSH2-37). `keep_start` cuts name, host and error to 24 cells, `…` included. The test renders through `status_bar::render_notice` at 60 and 80 cols, en+vi, with a NAME_MAX name, a 208-char host and a long error. See the new minor below.

### New findings
[minor] crates/vr-ide/src/commands/ssh_dialogs.rs:842 (answer, hk_cancelled) and :921 (timed_out, hk_timeout; now also reached from the new tick_waiting) — these two S10 notices skip the D-SSH2-37 24-cell cut
Scenario: a connection's saved name is 64 cells. S4 is cancelled, or it times out open or waiting. The notice uses `SshAsk::HostKey.name`, which is sanitized but not cut, so the full 64-cell name is shown. The same `Note::HostKeyCancelled`/`HostKeyTimeout` text built through `note_text` shows `nnn…` (24 cells). The same notice therefore reads two ways. At 60 cols it still fits 3 rows (about 140 cells), so nothing overflows.
Fix: in `answer` and `timed_out`, use `keep_start(&name, NOTICE_NAME_CELLS)`, or build the text with `note_text(.., &Note::HostKeyTimeout/Cancelled, ..)`. Add the 64-cell name case to the timeout test.

No other new defect in the changed lines.

## Files read
- `git diff 5bc87a6b e2fa3122` (all 8 files)
- crates/vr-ide/src/commands/ssh_dialogs.rs (State/Waiting, is_asking, open_ask, show, open_waiting, hold, tick_waiting, withdraw, answer, timed_out, keep_start, note_text)
- crates/vr-ide/src/ui/dialog.rs (starting_on, guarded, timing_out, tick, DialogWidget::tick, SecretField value/clear)
- crates/vr-ide/src/commands/dialog.rs (tick)
- crates/vr-ide/src/app.rs (open_dialog, answer_dialog, App::tick); window_frontend.rs request_quit; commands/search.rs:2685 (a test, take site)
- crates/vr-ide/src/event_loop.rs poll_interval (waiting dialogs keep being ticked)
- crates/vr-ide/src/i18n/ssh/{en,vi}_dialogs.toml hk_* keys; ssh_conn/store.rs NAME_MAX
- crates/vr-ide/src/ssh_dialogs_tests.rs every_note
- $TEAM_WS/04_dev_S2-15.md "## Fix round 1"; decisions.md D-SSH2-34/35/37

## Rule check S2-15
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | A held S9 keeps the typed text and its answer path: another_dialog_over_the_secret_dialog_holds_it_with_what_was_typed |
| AC-4 | pass | S4 is never lost and comes back on [Cancel]; Cancel → accept:false (hold + open_waiting) |
| AC-5 | pass | S5 still has no accept button; ssh said is dim after a blank row |
| AC-9 | pass | Unchanged |
| AC-11 | pass | Unchanged; vi Remove wording now consistent |
| SEC-S2-6 | pass | Unchanged |
| SEC-S2-8 | pass | Held widget moved, never cloned; withdraw and timeout drop it (Zeroizing); no answer from withdraw |
| SEC-S2-10 | pass | Keyring error sanitized then cut to 24 cells (a_notice_cuts_*) |
| SEC-S2-17 | pass | Timeout counts from the ask through hold and waiting; it is due once (tick takes the timeout); the dialog comes back on the start button with the guard restarted, so Enter there only Cancels |
| SEC-S2-18 | pass | Unchanged |
| SEC-S2-20 | pass | ssh said is still one sanitized line, now theme.dim |
| USER-13 | pass | Code decides hold, ageing and withdraw; every ask gives exactly one answer or is withdrawn |
| REAL | pass | REAL-12 S4 footer and S5 spacing match the wireframes (tests en+vi 80x24); S10 fits 3 rows at 60 cols; one consistency minor (hk_* name not cut) |
| EASE | pass | A held dialog comes back by itself once the screen is free |
| USER-21 | pass | Fixtures use web-prod, host.example, n/h repeats only |
| USER-22 | pass | No stubs; withdraw is a real API for S2-19 |

APPROVED

## Re-check quick pass 1
Diff `e2fa3122..HEAD`: ssh_dialogs.rs hk_cancelled (:838) and hk_timeout (:925) now use `keep_start(&name, NOTICE_NAME_CELLS)`, the helper `note_text` uses. Two tests added.
- Fixed with the same helper: yes.
- Tests fail without the fix: both assert the notice starts with 23 "n" + "…" and does not contain the 40-cell name; the old code printed the full name.
- No other behaviour changed: only the two format arguments.
- Other notices: every `app.warn` in ssh_dialogs.rs is :838, :925 (fixed) and :879 (clipboard `{kind}: {e}`, no connection name). All other name notices go through `note_text` (:964 cut). No notice left without the cut.
No findings.

## Rule check S2-15 (re-check)
| Rule | Result | Evidence |
|---|---|---|
| REAL-12 | pass | Notice text now fits the S10 rows with a long name |
| D-SSH2-37 | pass | 24-cell name cut on every SSH notice (grep of app.warn / app.tf / notice) |

APPROVED
