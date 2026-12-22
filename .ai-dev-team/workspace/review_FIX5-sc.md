# Review FIX5-SC (AC-5): SSH reconnect asks first

Commit 362925b0 (`team/fix5-sc`), parent edc4a0e0. Reviewed by reading only; no build or test was run.
Line numbers are of the commit. The old tests under `## Left for part 2` are not reported.

## Findings

### [major] crates/vr-ide/src/remote/lifecycle.rs:473 — Reconnect on an edited connection does not run the cycle it promises (AC-5)
Path: `answer_reconnect` → `SshAction::Retry` → `registry::retry` (registry.rs:1371, `Stalled => edited`) → rebuild.
Scenario: a server is connected; the user edits its saved host, user or port (the form says "changes apply at the next connect"); later the link drops. The question says "Your open tabs, unsaved text and waiting saves stay here. Reconnect now…". The user picks Reconnect.
Result: a new connect goes to the other target, and once it is up `leave_old_place` (registry.rs:1719) closes every tab of the old server and moves unsaved text to the recovery folder. The waiting save goes with the old `RemoteFs`. An edit of the sign-in only keeps the documents, but still drops the waiting save and closes the SSH terminal tabs (`retire_owned`).
AC-5 says Reconnect runs the existing cycle, and before this commit a drop did return to the old link. Text is not destroyed (recovery folder plus a notice), but the user agreed to the opposite. No test answers the question on an edited connection.
Fix: in `answer_reconnect` always call `retry_place(app, id)`, the cycle of that link, and leave the edit to the row's Retry. If the edit should win, ask with another text when the entry was edited, saying it connects to the new target and what happens to the tabs. Add a test that edits the host, drops, answers Reconnect, and checks target, tabs and `lost_saves`.

### [minor] crates/vr-ide/src/remote/lifecycle.rs:440 — The question can open in the middle of a mouse drag
Scenario: `input_count` grows on a mouse press only, not on drag or release. After a drop the user drags for more than 1 s to select text in a terminal. The question opens mid-drag and takes the release, so the copy on release (AC-2) does not happen and the drag must be repeated.
Fix: do not open while a button is held, or count drag and release for `input_seen`. Keep `input_count` itself unchanged, because `keys_unmoved` reads it.

### [minor] crates/vr-ide/src/remote/mod.rs:93 — The loop polls at 16 ms for as long as the question is unanswered, when a save was in flight
Scenario: a save is in flight at the drop. Its answer arrives, but `place_jobs::drain` holds it behind the dialog, so `pending() > 0` and `busy()` stays true. With the user away, the window wakes about 62 times a second instead of 20 until someone answers. Other dialogs have this too, but they follow a user action; this one opens by itself. `question_due` itself is fine: false while a dialog is open, cleared for places that no longer wait.
Fix: count pending jobs in `busy` only while no dialog, palette or picker holds them.

### [minor] crates/vr-ide/src/commands/explorer.rs:1462 — The tree is empty while reconnecting, against UI spec S1-e
Scenario: S1-e draws `reconnecting (2/3)` with the remembered rows listed. The section now goes offline at the drop, which clears its rows, so after Reconnect only the row and its status line show until the link is up (then the open folders are read again). Before, only a Retry after a give-up looked like this.
Fix: leader's choice. Either amend S1-e and the comment at explorer_ssh.rs:399 ("with the remembered rows"), or keep the rows of a dropped section.

### [minor] crates/vr-ide/src/ssh_conn/flow_err_tests.rs:1376 — A fixed 100 ms sleep decides whether the save counts as lost
Scenario: on a loaded CI runner the save's bytes are not all out after 100 ms. The save is then not a lost save, `lost_saves() == 1` never comes, and the test times out.
Fix: wait for an event (the fake helper received the write's end) instead of the sleep.

### [minor] Stale or unwrapped comments
- remote/lifecycle.rs:4 and :528: lines of about 170 characters left by the edit; wrap them.
- registry.rs:1652 "the place's supervisor reconnects it after a drop", remote/mod.rs:146, :305 and :581 "back by itself": a link no longer comes back without a yes.
- vr-remote/tests/reconnect.rs:542: blank line missing between two tests.

## For the leader
- decisions.md: D12 and D119-2 ("a drop auto-reconnects") are replaced by the user's AC-5, but no entry says so. Add one that supersedes both. UI spec F8 and S1-e, and the `b_offline` text of S5, need the same update.
- The notes have no `## Rule compliance` yet, and `cargo check --all-targets`, clippy, `ssh_sources` and `remote_guard` are open. Part 2 must close them before the DONE gate.

## Checked, no defect found
- Supervisor: a second answer to one drop is drained after the first wait. A yes sent during `adopt` can only follow a new drop, so it is kept. A drained Stop is safe, because its flag is set first. The thread ends on Stop, Closed and Drop; the subscriber goes at the next event or with the `Remote`.
- Drop before the subscription: events are subscribed before the state is read, and `ask` covers the earlier drop.
- Other paths: outside tests nothing uses `Started::Automatic`. Terminal start, file open, Explorer, media, search and git go through the live session, which refuses while the link is down. Session restore connects nothing. `ssh -O exit` runs only on the user's Disconnect, Remove, Retry or quit.
- Question lifetime: closed each pass when its place is gone, up or reconnecting; asked again when another dialog replaced it; closed as Not now by the window's close button.
- Not now and Esc change only the dialog. Documents, unsaved text and the lost save stay, and Retry sends the save again with its own id.
- Texts: en and vi match in keys and placeholders, and "Thử lại" and "Cây thư mục" are the names the UI uses. Exception: the promise in `reconnect_ask` (major above).

## Files read
| File | Read |
|---|---|
| crates/vr-ide/src/commands/dialog.rs | read |
| crates/vr-ide/src/commands/explorer.rs | read |
| crates/vr-ide/src/commands/ssh_dialogs.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/ssh/en_attempt.toml | read |
| crates/vr-ide/src/i18n/ssh/en_dialogs.toml | read |
| crates/vr-ide/src/i18n/ssh/vi_attempt.toml | read |
| crates/vr-ide/src/i18n/ssh/vi_dialogs.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/places.rs | read |
| crates/vr-ide/src/remote/lifecycle.rs | read |
| crates/vr-ide/src/remote/mod.rs | read |
| crates/vr-ide/src/remote_lifecycle_tests.rs | read |
| crates/vr-ide/src/ssh_conn/actions.rs | read |
| crates/vr-ide/src/ssh_conn/askpass.rs | read |
| crates/vr-ide/src/ssh_conn/flow_err_tests.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle_tests.rs | read |
| crates/vr-ide/src/ssh_conn/model.rs | read |
| crates/vr-ide/src/ssh_conn/registry.rs | read |
| crates/vr-remote/src/supervisor.rs | read |
| crates/vr-remote/tests/reconnect.rs | read |
| docs/remote.md | read |

Changed files: the whole diff, plus the surrounding code a finding or check depends on.

## Rule check TFIX5-SC
| Rule | Result | Evidence |
|---|---|---|
| AC-5 | fail | asks once, nothing starts before the yes, Retry is consent: hold. Reconnect on an edited connection does not run the existing cycle — lifecycle.rs:473, registry.rs:1371 |
| BASE-1 | pass | every hunk traces to AC-5; comment-only edits in actions.rs, askpass.rs, model.rs correct wording the change made wrong |
| BASE-2 | pass | `Supervisor::retry` keeps its signature; `LinkState` and `RemoteEvent` unchanged |
| BASE-6 | fail | unwrapped and stale comments (minor finding); `rule-checks.sh comments` in the worktree listed only part 2's uncommitted lines, so the commit's comments were judged by reading |
| BASE-7 | pass | `rule-checks.sh commits edc4a0e0` → `BASE-7 ok`; author mvanvu, no attribution |
| BASE-8 | pass | no manifest or lockfile in the diff |
| BASE-9 | pass | no new input, secret or log output; host-key and secret grants of a reconnect unchanged (askpass.rs comments only); target and name sanitized as before |
| BASE-12 | pass | the commit holds only repository files |
| BASE-16 | pass | reuses `ConfirmDialog::guarded`, `SshAction::Retry`, `retry_place`; `saved_name` extracted, not copied |
| BASE-20 | pass | `link_given_up` and `Msg::Event` have no reader left (git grep) |
| BASE-21 | pass | notes hold no secret |
| BASE-22 | pass | `rleave.reconnect*`, `rleave.not_now` follow the neighbouring keys in both languages |
| BASE-23 | fail | Reconnect in the question, row Retry and header retry have tests; Reconnect on an edited connection has none (major finding) |
| BASE-25 | n-o | guard not run yet; open in the notes, part 2 |
| BASE-32 | fail | compared D12, D118-4, D119-2, D-SSH2-63, D-SSH2-84 revised (held secret), D-SSH2-85, D-FIX5-1, D-FIX5-2. D118-4 and the D-SSH2 ones hold. D12 and D119-2 are contradicted at the user's request (AC-5), so no code defect; the superseding entry is missing (leader) |
| BASE-33 | n-o | not seen against a real sshd; needs ssh_e2e or qc on the build |
| BASE-35 | pass | USER-13 (code decides, the user consents), USER-21 (placeholders only), USER-25 (docs/remote.md is short and plain) |
| BASE-37 | n-o | needs a real drop on a build; the question was not seen on a running app (notes) |
| BASE-42 | fail | fixed 100 ms sleep the assertion depends on — flow_err_tests.rs:1376 (minor finding) |
| BASE-45 | pass | AC-5 is in 01_spec-fix5.md with the text used here |
| BASE-46 | n-o | runtime evidence comes with the QC task |
| BASE-47 | pass | readers of a `Stalled` link searched: status segment, row state, section, quit count, terminal start, place jobs, forget; none still shows it as reconnecting |
| BASE-56 | pass | no option or abstraction beyond the task |

n-a: BASE-26, BASE-28, BASE-36, BASE-39, BASE-44, BASE-53, BASE-55 (no rewrite, foreign code, app scope line, schema, client fake adapter, expiring value or web e2e suite in this task) · BASE-27, BASE-30 (no shared database or demo records) · BASE-38 (formatter use not visible in the diff) · BASE-48, BASE-52 (leader's reports and request notes) · BASE-10 (merged into COST-26)

CHANGES_REQUESTED

## Re-check round 1

Commit faa3d402 (parent 362925b0). Read from the commit only; no build or test was run. Line numbers are of the commit.

### Earlier findings
| Finding | State |
|---|---|
| major, Reconnect on an edited connection | fixed: `answer_reconnect` runs only `retry_place`, which never plans a connect. The restarter keeps its own entry and link, so the target cannot change. Host, sign-in and deleted entry are tested (tab, unsaved text, terminal tab, lost save, 1 plan). What is left is wording, finding 1. |
| minor 1, drag | fixed |
| minor 2, 16 ms polling | fixed |
| minor 3, S1-e | settled by D-FIX5-5, comment corrected |
| minor 4, fixed sleep | the sleep is gone; the new wait has a race of its own, finding 2 |
| minor 5, comments | fixed |

### Findings

#### [minor] crates/vr-ide/src/ssh_conn/connector.rs:317, commands/explorer_ssh.rs:103, i18n/ssh/en_dialogs.toml:24 - A Reconnect stopped by the edit gives a wrong reason and offers no Retry
Scenario: the host, user, port or sign-in was edited and the stored secret now belongs to the new entry (or the secret was only held in memory: the edit drops it). The link drops, the user picks Reconnect. The restart gets no secret and ends as `NeedsInput`. The user sees "SSH: login needed" and the row "server asked for input · Details". Details says the host "asked for a one-time code or other input" and names the edited host, which was not contacted. The edit is not mentioned. The row has no Retry in this state; the way on is Connect in its menu, which runs `registry::retry` with the edit. docs/remote.md and the notes say Retry.
Related: the question offers "or later with Retry" with tabs and waiting saves staying. After a host edit that Retry goes to the new server, closes the old tabs, puts unsaved text in the recovery folder and drops the waiting save (D-FIX5-6 accepts the behaviour; only docs/remote.md tells it).
Loss: none found. The stop changes only the link state; a tab whose save failed stays modified and still holds that text; the newer secret is neither sent to the old server nor deleted (`GrantError::Newer`).
A password changed alone, with the same host, user, port and sign-in, is not this case: its binding is the same, so Reconnect uses the new password.
Fix: (a) small: when the stop is `NeedsInput { jump: false }` and the live entry differs from the saved one (`same_link`), show a text of its own: "the connection was edited; the old server can no longer be signed in to. Connect uses the edit, closes the old tabs and keeps unsaved text in the recovery folder", with Connect on the row. Add a test with a replaced password. (b) smallest: name Connect as well as Retry in docs/remote.md. The leader chooses.

#### [minor] crates/vr-ide/src/ssh_conn/flow_err_tests.rs:1448 and :1500 - `lost_saves() == 0` is true before the save landed
Scenario: `resend_lost_saves` empties the list with `mem::take` (vr-remote fs.rs:828) before it sends. The link already shows Connected then. A pass that falls between the take and the server's answer (temp file, two fsyncs) ends the wait. The next line reads the file and finds "a\n" instead of "held a\n"; or the save after it starts before the new token is set and opens the "changed on the server" question, so "the next save" times out. The passes are 5 ms apart and the file is on a real disk, so a CI runner can hit it. Both tests are affected, the second one three times per run.
Fix: wait for the end of the restore, for example the `rlife.reconnected` notice, which follows the resend, and then check `lost_saves()` and the file. Do this before the push (USER-24).

### Asked in the brief
1. Reconnect after an edit: always the server that dropped, own cycle, nothing lost. Told enough: no, finding 1.
2. `mouse_held` cannot stay set for good in the window: a release outside sends `Up` and then the off-window `Moved`; a lost focus clears both `MouseInput::held` and `mouse_held`; the next motion without a button clears it. While it is set the loop still looks every 50 ms. In a terminal no focus events are asked for (frontend.rs:230), so there a release the terminal never reports holds the question until the next mouse event. The notice, the status row and Retry are there meanwhile. Not filed.
3. Slower polling: nothing is lost or late. `busy` and `drain` use the same `held`, so only answers that could not be applied anyway stop the fast loop. The loop still wakes at least every 50 ms. The input that closes a dialog, the palette or the picker is followed by `drain` in the same step. The picker's own answers are polled in every pass and never used this flag. Waiting closes (`leave_when_saved`, `finish_waiting`) read `pending` in every pass, unchanged.
4. Adapted tests: none weakened. Each one waits for `Stalled`, most check that nothing started, then gives the yes and keeps its old checks. `drop_shows_only_in_own_tabs` changed its expectation as D-FIX5-5 says. sshd and real-helper tests, line by line: `ssh_e2e` waits for the question of that very place, checks that no new master exists, answers by label and keeps "reconnecting shown" and "no question on a reconnect". `e2e_drop` and `e2e_install` subscribe before the drop, wait for `Stalled` and then call `retry()`, so the yes cannot come before the state. No other e2e test relies on an automatic reconnect (`e2e_sshd` starts no supervisor). They were not compiled since the `testkit.rs` change (notes): clippy with all targets must close that.

### Question 5, apart from the verdict: save that landed just before the drop
As worded in the notes: not a defect. `changed_docs` leaves out every file with a lost save. The resend finds identical bytes on the server, writes nothing, and sets the new token. So a landed save is not reported as changed.
A real, narrow defect next to it: `adopt` makes the link Connected (`replace_session`) before it re-arms the watches, hashes the other known files and sends the lost saves again. Until that ends, the file's known token is the one from before the landed save.
- Landed save, user saves again in that window: `save_own` gets a conflict, the hash differs from the old token, and the "changed on the server" question opens about the user's own save. After Cancel the tab stays marked, so the next plain save asks again.
- Save that did not land, user saves again in that window: the newer save lands, the older resend conflicts, and a notice wrongly names the file as changed. The compare-and-swap keeps the newer text.
- Time-out: not found. `r1-red.log` shows the test's 30 s wait running out with no save error in the notices, which fits the open question (inferred from the code; the log does not print the dialog).
- Since: 3c2cab10 (2026-11-28), order and exclusion in the same commit (`git blame` supervisor.rs:613-624). Not caused by this task.
- This task: slightly more likely, because the user now starts the reconnect, watches for it and may save as soon as it is up. The window is not longer.
- Severity: minor. No text is lost, but the question is wrong. The window is a few round trips, longer with many or large open files or a slow link.
- Reproduce: open a.txt and a large second file; hold the answers (`cut_answers`), save a.txt, wait until it is on the server, kill the link, Reconnect; when the row shows Connected, while the second file is still being hashed, type and save a.txt. The question opens.
- Fix, as its own task: keep a lost save in the list until its resend ended, and let `save_own` take a server version whose sha256 is that of the lost save as its own. Sending the lost saves before the hashes only shortens the window.

## Files read
| File | Read |
|---|---|
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/commands/explorer_ssh.rs | read |
| crates/vr-ide/src/event_loop.rs | read |
| crates/vr-ide/src/media_reconnect_tests.rs | read |
| crates/vr-ide/src/place_jobs.rs | read |
| crates/vr-ide/src/remote/lifecycle.rs | read |
| crates/vr-ide/src/remote/mod.rs | read |
| crates/vr-ide/src/remote_lifecycle_tests.rs | read |
| crates/vr-ide/src/remote_terminal_tests.rs | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_offline_en_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_offline_vi_80x24.snap | read |
| crates/vr-ide/src/ssh_conn/flow_err_tests.rs | read |
| crates/vr-ide/src/ssh_conn/flow_tab_tests.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle_tests.rs | read |
| crates/vr-ide/src/ssh_conn/registry.rs | read |
| crates/vr-ide/tests/ssh_e2e.rs | read |
| crates/vr-remote/src/testkit.rs | read |
| crates/vr-remote/tests/e2e_drop.rs | read |
| crates/vr-remote/tests/e2e_install.rs | read |
| crates/vr-remote/tests/reconnect.rs | read |
| docs/remote.md | read |

Changed files: the whole diff, plus the surrounding code a check depends on (supervisor.rs, fs.rs, watch.rs, connector.rs, secret_store.rs, vr-server fs_write.rs, vr-window mouse.rs and app.rs).

## Rule check TFIX5-SC round 1
| Rule | Result | Evidence |
|---|---|---|
| AC-5 | pass | nothing starts before the yes; Reconnect is one cycle of the place's own link (lifecycle.rs:478); Not now changes only the dialog; lib tests green in `r1-lib.log` |
| AC-8 | pass | flow_tab_tests.rs `a_closed_tab_ends_its_shell_and_opening_again_reuses_the_connection`: shell gone, 1 connect, 1 master, 1 login, 1 helper before and after. Fake masters; real ssh processes not counted |
| BASE-1 | pass | every hunk traces to round 1 or an adapted test |
| BASE-2 | pass | no wire or public contract changed; `ServerHandle::cut_answers` is test harness |
| BASE-6 | pass | listed comments fixed; new ones state a trap |
| BASE-8 | pass | no manifest or lockfile in the diff |
| BASE-9 | pass | a secret bound to the edited entry never reaches the old server (`grant_current` gives `Newer`; `set_entries` drops the held copy) |
| BASE-16 | pass | `place_jobs::held` shared by `drain` and `busy`; `retry_place` reused |
| BASE-20 | pass | the removed branch of `answer_reconnect` left nothing unused in the commit |
| BASE-22 | pass | `mouse_held`, `held`, `cut_answers` follow their neighbours |
| BASE-23 | pass | question with edited host, edited sign-in, deleted entry; row Retry with an edit. The replaced secret has no test (finding 1) |
| BASE-32 | pass | D-FIX5-4, D-FIX5-5, D-FIX5-6 hold |
| BASE-35 | pass | USER-13 code decides; USER-21 placeholders only; USER-25 two short plain sentences added to docs/remote.md |
| BASE-42 | fail | race in a wait of two tests, finding 2 (minor: not a fixed deadline) |
| BASE-46 | n-o | no run of the final build was seen; ssh_e2e runs in CI, the question was not seen on a running app |
| BASE-47 | pass | readers of `pending` searched: lifecycle.rs:767, actions.rs:923, remote/mod.rs:93; readers of a dropped state unchanged since the first review |
| BASE-56 | pass | one field, one shared function; no option added |
| GOLDEN-1 | pass | both `s5_details_offline` snapshots compared old to new: only the body text changed, it matches `b_offline`, wraps inside the box, nothing clipped; the vi box is one row shorter |

Still open before the DONE gate: steps 1 to 5 of `## State` in the notes (vr-remote tests, `ssh_sources`, `remote_guard`, fmt, clippy with all targets, compliance table).

APPROVED


## Re-check quick pass 1

Commit 20cd3fa0 (parent faa3d402). Read from the commit only; nothing was built or run. Test results are read from the logs in `qa-artifacts/FIX5-sc/qp1/`. Line numbers are of the commit.

### Earlier findings
| Finding | State |
|---|---|
| minor 1, wrong reason after an edit | fixed for an edited entry. The same wrong text without an edit is finding 1 |
| minor 2, wait ends before the resend | fixed: both tests wait for the "reconnected to" notice. supervisor.rs:614 sends the lost saves and :624 emits `Reconnected` after that returned; `lost_saves()` and the file are checked after it |

### When `Fail::Edited` is set
It is worked out on every pass (lifecycle.rs:397-403) while the link is `Failed(NeedsInput { jump: false })` and `live.entry` differs from the saved entry in user, host, port or sign-in.
| State | Shown | True |
|---|---|---|
| edited, Reconnect stops for lack of a secret | `connection edited · Connect` | yes |
| several edits | compared with the entry of the connect, not with the previous edit | yes |
| name or folder edited only | not `Edited` | yes |
| edited after a stop for a real code prompt | `connection edited` | yes: the old details did not sign in, Connect uses the edit |
| connected again | `take_live` drops the old link; the new attempt has its own state | yes |
| edited back, or deleted in another window | `server asked for input · Details` | no, finding 1 |

Click, Enter on the status row, and the highlighted menu item all run Connect. It reaches `registry::retry`, which always rebuilds for a login stop, with the edited entry. Details offers only Close and names Connect, which the row and the menu have. Its sentence on closing tabs matches `registry::place`: only another target closes them, and only once the new connect is up.

### Findings in this diff
None.

### The three points the developer left
#### 1. [minor] crates/vr-ide/src/ssh_conn/lifecycle.rs:399 - No secret and no edit still says "server asked for input" (the deleted connection)
Scenario: the entry was deleted in another window, or edited and edited back, or its keyring item is gone. Reconnect stops because vr-ide has no secret, yet Details says the host "asked for a one-time code" and advises a terminal sign-in. Connect in the menu works and asks for the password. The "none" case at flow_err_tests.rs:1581 deletes the keyring item and expects this wrong text.
Predates this task. No loss; the way on is there, but the reason is false.
Fix: give the missing secret its own `LoginStop` in connector.rs `give_secret` (`Ok(None)`, `Mismatch`, `Newer`, `Absent`), apart from `Refusal::NotAsked`. Show "no saved password or passphrase · Connect"; `Edited` stays the text when the entry differs. Change the "none" case with it.

#### 2. [major, predates this task, not counted in the verdict] crates/vr-ide/src/ssh_conn/lifecycle.rs:397, actions.rs:789 - Another stop of an edited connection blames the edited host
`state_of(&v.entry, ..)` and `details` use the edited entry, while Reconnect went to the old server.
Scenario A, the reason for `major`: the server moved, so the user edits the host to moved.example; its old address now answers with another key. The link drops, the user picks Reconnect. The dialog "Host Key Changed" and its notice say that the key of moved.example changed and that someone may be intercepting. Copy Command gives `ssh-keygen -R moved.example`. That host was never contacted; running the command removes its valid key, so the next connect must trust a key anew. Nothing is run or sent by vr-ide itself.
Scenario B, `minor` alone: a refused key says "moved.example did not accept the key file"; `offline` says "The connection to moved.example was lost". An edited sign-in can also name the wrong class (password instead of key).
Same code at edc4a0e0 (`state_of(&v.entry` at :397, the hint at :452). By reading only, not reproduced.
Fix: in `follow_links` pass `&live.entry` to `state_of`; in `details` and the state notices use `live.entry` for the host while the connection has a live link, keeping the shown name. Test: edit the host, drop, Reconnect ends with `HostKeyChanged`; the body, the notice and the command name the old host. Its own task.

#### 3. Status row: not a defect
For this state the status row shows `SSH: web-prod — failed` (`segment_for`, `Failed(_)`), not "login needed". That text is in the notice, `…: SSH: login needed`. Both are true, name no wrong server and send the user to the row, which gives the reason.

### For the leader
The state table of `02_ui-spec-ssh2.md` (:165) and its text lists have no row for `connection edited`. The spec needs it, with the decision to add the state.

## Files read
| File | Read |
|---|---|
| crates/vr-ide/src/commands/explorer_ssh.rs | read |
| crates/vr-ide/src/commands/ssh_dialogs.rs | read |
| crates/vr-ide/src/commands/ssh_form.rs | read |
| crates/vr-ide/src/explorer_tests.rs | read |
| crates/vr-ide/src/i18n/ssh/en_dialogs.toml | read |
| crates/vr-ide/src/i18n/ssh/en_explorer.toml | read |
| crates/vr-ide/src/i18n/ssh/en_form.toml | read |
| crates/vr-ide/src/i18n/ssh/vi_dialogs.toml | read |
| crates/vr-ide/src/i18n/ssh/vi_explorer.toml | read |
| crates/vr-ide/src/i18n/ssh/vi_form.toml | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_en_160x48.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_en_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_vi_160x48.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_vi_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_edited_en_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_edited_vi_80x24.snap | read |
| crates/vr-ide/src/ssh_conn/actions.rs | read |
| crates/vr-ide/src/ssh_conn/flow_err_tests.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle.rs | read |
| crates/vr-ide/src/ssh_conn/model.rs | read |
| crates/vr-ide/src/ssh_conn/registry.rs | read |
| crates/vr-ide/src/ssh_dialogs_tests.rs | read |
| crates/vr-ide/src/ssh_form_tests.rs | read |
| docs/remote.md | read |

Changed files: the whole diff, plus the code a check depends on in connector.rs, secret_store.rs, attempt.rs, explorer.rs, explorer_menu.rs, remote/lifecycle.rs and supervisor.rs.

## Rule check TFIX5-SC quick pass 1
| Rule | Result | Evidence |
|---|---|---|
| AC-5 | pass | no change to the question or the cycle; `Edited` changes only what a stopped cycle shows; `qp1/lib.log` 1283 passed |
| BASE-1 | pass | every hunk traces to one of the two minors |
| BASE-6 | pass | new comments state a trap, at most 3 lines, no history |
| BASE-9 | pass | the diff touches no secret path. `grant_current` refuses the edited entry's secret to the old server (`Newer`); the host case of the test sees `refuse:auto`. The new text holds no host; nothing is logged |
| BASE-16 | pass | `registry::same_link` reused, visibility `pub(super)` |
| BASE-20 | pass | nothing removed; `NeedsInput` and its texts stay used |
| BASE-22 | pass | `row_edited`, `row_edited_short`, `st_edited`, `edited_body` follow their neighbours, en and vi |
| BASE-23 | pass | host edit, sign-in edit and no edit tested; menu Connect run, click and Enter checked through `plan`. Edited back and deleted have no test (finding 1) |
| BASE-32 | pass | D-FIX5-4, D-FIX5-5, D-FIX5-6 hold: Reconnect still goes to the old server, 1 plan until Connect |
| BASE-35 | pass | USER-21: placeholders only; USER-25: two short plain sentences in docs/remote.md |
| BASE-42 | pass | both waits end on an event after the resend; no new fixed deadline |
| BASE-46 | n-o | the notes say the row was not seen on a running app; `ssh_e2e` compiled only, CI runs it |
| BASE-47 | pass | own search of `Fail::NeedsInput`: plan, status_forms, show_details_with, fail_text, own_detail, state_changed; all handle `Edited` |
| BASE-56 | pass | one enum value, one condition |
| GOLDEN-1 | pass | 4 `s1i_host_key_check_failed`: only the new row in place of two blank lines, long form at 160, short form with Connect at 80. 2 `s5_details_edited`: text equals the toml, wraps inside the box. Nothing clipped |

APPROVED
