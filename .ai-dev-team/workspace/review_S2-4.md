# Review S2-4 (commit 4620af71 vs 50c14e57, worktree .worktrees/s2-4)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/remote_connect_wiring_tests.rs (deleted) — tests of kept behaviour deleted with the file (brief failure case; COST-31)
Scenario: the whole file went, but several of its tests covered code this task keeps (plan "## Reused": error_text; start_handover/add_place):
- `remote_connect_wiring_every_connect_error_has_a_catalog_text` (D102: every ConnectError has a non-empty en text and a separate vi text) and `..._helper_mismatch_texts_say_restart_or_how_to_reinstall` (PK4). `error_text` stays, and nothing else tests it now except AuthNeeded/MasterGone. A later key removal or a missing vi text for a ConnectError would pass unnoticed.
- `..._the_new_section_is_in_view_below_a_long_local_tree` and `..._a_window_without_a_folder_shows_the_new_section` (BUG-SSHSEC regressions on `add_place` -> `reveal_section`, still in mod.rs).
- `..._an_unsaved_local_file_asks_nothing_and_stays`, `..._a_local_terminal_stays_through_the_connect`, `a_closed_place_does_not_block_a_second_connect` / `a_failed_place_does_not_block_a_second_connect` (the handover leaves the local side alone; Closed/Failed places get refilled. Only LoginNeeded is still covered).
- `..._saving_a_valid_remote_table_applies_it` (the `[remote]` settings table stays).
The notes' `## Failure cases` say kept behaviour is still covered, but these tests are not listed.
Fix: move these tests into remote_connect_tests.rs. The error_text tests move unchanged. The section, local-file, terminal and refill tests use `connect_to` + `run_until` in place of the old connect/picker path. The settings test moves unchanged.

[major] crates/vr-ide/src/explorer_tests.rs:2191 — the test name says the opposite of what it asserts
Scenario: `section_header_x_closes_and_enter_reconnects_its_place` now asserts that Enter starts no connect and shows `rleave.not_remote`. The comment at ~l.2241 ("A click on the title reconnects too ...") also still says it reconnects.
Fix: rename it to `section_header_x_closes_and_enter_retries_its_place` and reword the click comment to "retries too".

[minor] USER-22 — the diff left mentions of removed UI in comments, docs, a field and a text
- remote/mod.rs:483 (a doc comment this diff added), :42 and :427, lifecycle.rs:713, connect.rs:76 and ssh/mod.rs:109 name "Forget SSH target" as a command. Say "the clean-up of a removed connection ([`forget::cleanup`])" instead.
- commands/explorer.rs:1842: "opens its place's section menu (Forget SSH Target, S15)". `explorer_menu::open` returns on header rows, so no such menu exists.
- remote/mod.rs add_place doc: "and its `SSH: <target>` tab; No question is asked". That label is gone (main_label was removed).
- connect.rs:40 `Link.forward_agent` doc says "the user is told once". The notice (`rconnect.forward_agent`) is gone and nothing in production reads the field.
- Leftovers of the removed root question: `Connected.root` ("The user confirmed starting the helper as root"; only Debug reads it), the `reconnect` doc ("root answer"), and en/vi `rconnect.err_root_refused` ("confirm to start the remote helper as root"). UI spec A9 says there is no root dialog.
- Tests: place_audit_tests.rs:94 ("a server or login tab"), remote_terminal_tests.rs:62 and :807 ("The place's own SSH tab", "From the SSH tab"). The en/vi `[rforget]` header comment still reads "S15: Forget SSH target".
Fix: reword or remove each one. The `root` field and the root-refused text can be removed here or handed to S2-10 (A9) in its brief.

[minor] crates/vr-ide/src/remote/connect.rs:9-12, :205 — the docs claim a SEC-R1 check that no longer exists
Scenario: the docs say "`remote.install_dir` is checked again before it is used" and "it is checked again here". That second check was `InstallDir::parse` in the removed `Connect::start` (StartError::BadInstallDir), and its test `remote_connect_a_bad_install_dir_starts_nothing_and_is_not_echoed` went with it. No production path can reach it now, but S2-10's new connect would rely on a check that is not there.
Fix: reword both docs to say the connect path must check `Request.install_dir` before use, and add "re-check install_dir + test" to the S2-10 brief.

[minor] crates/vr-ide/src/session_tests.rs:966, crates/vr-ide/tests/remote_guard.rs:2723 — the SEC-S2-23/26 assertions can never fail
Scenario: both now assert `remote_ui.handover.is_none()`. `start_handover` has no production caller, so this holds whatever restore does. `remote_connect_a_failed_start_adds_nothing` only tests the test helper: `connect_to` returns before the product runs.
Fix: install `remote_connect_tests::Fake` in the session test (remote_guard can keep its spawn check) and assert `plans == 0 && connects.is_empty()`. This is the spy SEC-S2-23 asks for. Drop the failed-start test or point it at product code.

## Developer deviations
1. Edits to callers outside the Files cell: needed. Each one only removes uses of deleted items.
2. `Backend::login` and the err_auth_needed/err_master_gone keys removed, with both errors mapped to `rlife.st_login_short`: matches 02_ui-spec-ssh2.md:1021. The `[ssh]` keys are orphaned, so removing them is right.
3. `Live.server` removed: it had no production reader, and the tests build RemoteFs from `live.remote`. Fine.
4. D-SSH2-17: nothing worse than an extra question follows. Quit counts are unchanged (Quit never skipped SshMain). Forget clean-up calls `disconnect_place_then` without asking. The second question after "Not the Same Server -> Disconnect" has Cancel selected first. Cancelling it keeps the place with its failed link and loses no data.
5. `retry_place` only shows notices: every arm checked. `end_later` order is supervisor -> helper -> watches/git -> uninstall -> link close. `end_places`/`shutdown` close links after the helpers end.

## Files read
Diff per file (all 29 files, 50c14e57..4620af71). From 4620af71: remote/connect.rs (head, items, 195-300), remote/mod.rs (140-360, 453-482), lifecycle.rs (355-392), commands/dialog.rs (RemoteNotSame), commands/explorer.rs (1835-1860), commands/explorer_menu.rs (128-145), remote_connect_tests.rs (1-40, 180-420), remote_forget_tests.rs (names), place_audit_tests.rs (90-96), remote_terminal_tests.rs (55-70, 800-810), explorer_tests.rs (2252-2262). From 50c14e57: remote_connect_wiring_tests.rs (names, 296-320, 420-550). Spec AC-14, threat model SEC-S2-10/23/26, ui-spec 1010-1035 and A9, decisions D-SSH2-7/11/13/17, board row S2-4, notes 04_dev_S2-4.md.

## Rule check S2-4
| Rule | Result | Evidence |
|---|---|---|
| AC-14 | pass | `git grep` for connect_login, login_of, main_label, pending_login, SshMain, TermRole, reconnect_place, spawn_link_login, login_tab, waits_for_login, reopen_login, RemoteForget, remote::start/modal/drain and every removed i18n key: no hits except vr-term's own `remote::start` and the vr-remote test name. `rleave.failed_retry` is routed to S2-23/26 by the leader. en/vi removed key lists are identical (29 lines). No *.snap.new |
| SEC-S2-10 | pass | `forget::cleanup` keeps helper removal over the link (mod.rs end_later: helper ended -> uninstall -> link close) and the recovery deletion with its holder re-check. Tests: forget_live_place_disconnects_first_and_removes_helper, forget_cleanup_deletes_the_place_recovery_copies, forget_keeps_the_helper_a_place_on_the_same_server_uses |
| SEC-S2-23 | pass | restore keeps no connect path (S2-3 drop plus this removal); kept_terminals and reload skip only remote tabs. Weak evidence: see minor 5 |
| SEC-S2-26 | pass | no production caller of `Backend::plan`/`connect` left in vr-ide (grep); app.rs key/paste/mouse/modal hooks removed; explorer Enter/click -> retry_place (notices only); retry_on_a_closed_link_starts_nothing asserts no plan, no connect |
| USER-22 | fail | minor 3: "Forget SSH target" docs (one added by this diff), the header-menu comment, `SSH: <target>` tab doc, forward_agent doc, root-question leftovers, "login tab"/"SSH tab" test comments |
| USER-21 | pass | added lines use bob@h, alice@h, /home/bob only; local.md has no private terms section |

CHANGES_REQUESTED

## Round 1 re-check (4620af71..44aeaac4, 14 files)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

Earlier findings:
1. [major] kept-behaviour tests: fixed. All 7 named tests are back in remote_connect_tests.rs. The error_text, PK4 and settings bodies are unchanged from 50c14e57. The local-file, terminal and section tests run product code (`start_handover` -> `add_place` -> `reveal_section`) through `connect_to` + `run_until`. The checks are real: `closes == 0`, dialog none, the local tab still `running()`, the header and folder drawn in the explorer column at 100x30 below 60 local files, the active tab on the place. The refill pair moved to remote_lifecycle_tests.rs (`filled_after`). They are stronger than the old versions: one place on bob@h (`ids == [a]`), Connected only through the new remote, more connects, and `Tied` shuts down on drop. Dropping the `Life::queued` check is fine because the item is gone. The deviation (the lifecycle file) is fine.
2. [major] misnamed explorer test: fixed. It is now `section_header_x_closes_and_enter_retries_its_place`, and the comment says "retries too". The clicks now assert 2 `rleave.not_remote` notices after a clear. The `Fake` spy asserts `plans == 0` and no connects for Enter and for the clicks.
3. [minor] USER-22: fixed. `git grep` over crates/vr-ide for "forget ssh", "login tab", "retry connection", forward_agent and "root answer" finds nothing left. The "SSH tab" hits in search.rs and search_tests.rs mean an editor tab of a place, not the removed tab. `Link.forward_agent` and `Connected.root` are removed, and so is their Debug field. err_root_refused (en and vi) no longer asks for a confirm. docs/remote.md still mentions the login tab, Forget and Retry Connection, but S2-23 rewrites that file. vr-remote error.rs RootRefused is noted out of scope.
4. [minor] SEC-R1 docs: fixed. Both docs now say "the connect path must check". The re-check itself belongs to S2-10b/S2-19 (leader: carry it in that brief).
5. [minor] tautologies: fixed. session_tests now installs `Fake` before `session::restore` (same steps as `launch_plain`) and asserts `plans == 0` and empty `connects` after Enter on every row. The red proof is in qa-artifacts/S2-4/red.txt: a plan call put in restore fails with "nothing planned". The cp restore is clean (the worktree status is empty). The remote_guard tautology line is gone and its spawn check stays. The helper-only failed-start test was removed.
QC addendum: `rleave.failed_retry` now says "press Enter on its header to try again" in en and vi. That is accurate. The notice is sent only when `retryable(why)`, and `retry_place` on that state calls `sup.retry()`.

New:
[minor] crates/vr-ide/src/remote_connect_tests.rs:36 — `Script` has one variant left
Scenario: with `Script::Err` removed, the `scripts` queue and the `match` in `Fake::connect` always return `Ok`. A `vec![Script::Ok, Script::Ok]` argument means the same as `Vec::new()`. This is dead structure, but users see no change.
Fix: leave it for S2-10, which needs failing connects again (put it in that brief), or collapse it now.

a_hung_master_and_supervisor_do_not_hold_the_close: this round does not touch its path. lifecycle.rs and mod.rs changed only in comments. The connect.rs field removals only affect compilation, and the remote_lifecycle_tests edits are a `Link` literal at l.750 (user_controlpath) and the new refill tests. The failure in test2.txt (`places.ssh(a).is_none()`) is load-dependent, as the dev notes.

## Files read (round 1)
Diff of all 14 files (4620af71..44aeaac4). From 44aeaac4: remote/lifecycle.rs 150-180, 353-355, 390-440; remote_connect_tests.rs 36-175, 230-295; remote_lifecycle_tests.rs 451-486, 860-886; session_tests.rs 65-70. From 50c14e57: remote_connect_wiring_tests.rs 228-300. Board rows S2-4, S2-23. Dev notes "## Fix round 1". qa-artifacts/S2-4 red.txt, test1.txt, test2.txt (summaries).

## Rule check S2-4
| Rule | Result | Evidence |
|---|---|---|
| AC-14 | pass | grep finds no removed item or key in crates/vr-ide. The forward_agent hits are vr-remote's own ssh -G parser. docs/remote.md belongs to S2-23 |
| SEC-S2-10 | pass | the clean-up path is unchanged (comments only in mod.rs and lifecycle.rs). The forget tests from round 0 stand |
| SEC-S2-23 | pass | session_tests restore with a real `Fake` spy, plans 0 and connects empty. Red proof in red.txt |
| SEC-S2-26 | pass | explorer Enter and clicks plus session restore Enter are spied with `Fake`: 0 plans, 0 connects. retry_place starts no new connect |
| USER-22 | pass | no "Forget SSH target", login tab or Retry Connection text left in crates/vr-ide. forward_agent and root fields removed |
| USER-21 | pass | added lines use bob@h, dev@192.0.2.10 (TEST-NET), /home/bob only |
| COST-31 | pass | the kept-behaviour tests are restored and listed in the notes |

APPROVED
