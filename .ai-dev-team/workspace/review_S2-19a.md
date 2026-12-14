# Review S2-19a — Actions core (code + security)

Diff: `git -C .worktrees/s2-19a diff d97db537 93c8b885` (actions.rs, actions_tests.rs, mod.rs, lifecycle.rs, lifecycle_tests.rs, session.rs).

## Findings

[major] crates/vr-ide/src/ssh_conn/actions.rs:215-219 — a store refused during the run hides live connections
Scenario: web-prod is connected (or connecting). The store file is edited by hand with a typo, or chmod g+w, while the window runs. `check_store` reloads it and gets `Refused`. `show_section` then sets `conns: Vec::new()`. The connected row and its tree leave the explorer, so Disconnect, Edit and New Terminal are unreachable from the row until restart. The registry still holds the connection, because `load_saved_connections` skips `set_entries` on Err. S1-k ("no connection rows") was written for a refusal at load, when nothing is connected. This task's live reload creates the mid-run case.
Fix: while refused, keep the refused row and still list the registry views that have `live`/an attempt (the explorer renders both fields of `SshView`). Or apply a mid-run refusal only to idle rows. Add a test: connected row, then file made 0666, then the row stays and the refused row shows.

[major] crates/vr-ide/src/ssh_conn/actions.rs:677-682 — AC-11 fail: Remove of a disconnected entry neither deletes its recovery copies nor says they are kept
Scenario: web-prod is not connected and has recovery copies in the recovery folder. Remove opens S7 with `recovery: Vec::new(), unmatched: false`. `lifecycle::remove` runs `forget::cleanup` only when there is a place. The copies stay on disk, and S7 neither lists them (spec S7 "not connected" mock: `1 recovery copy … is deleted`) nor shows the existing `rm_unmatched` line. The user is told the connection is removed, but its unsaved server text stays without notice. The notes list this under Left, yet mark AC-11 pass.
Fix (cheapest): for a disconnected entry, set `unmatched = true` when the recovery folder holds SSH copies (same test as `forget::unmatched`: a name containing `-ssh-`), so S7 says they are kept. Full fix: match the copies through a prefix saved with the entry and delete them in `lifecycle::remove`. Either way, add a test, or the leader moves it to S2-19c as a tracked item with a decision line.

[major] crates/vr-ide/src/ssh_conn/actions.rs:706-707 — a second Save All removal silently drops the first
Scenario: connected A has an unsaved remote file. Remove, then Save All: the save is `Pending` and `removing = Some(A)`. Before that save ends, the user does the same on connected B: `removing = Some(B)`. A is never removed and gets no `NotRemoved` notice. Also, `save_then_remove` and `finish_removing` (Pending, then removed; save failed, then `rm_not_saved`) have no test. This is behaviour the task added.
Fix: make `removing` a `Vec<(ConnId, PlaceId)>` (each resolved in `finish_removing`), or refuse the second one with a notice. Add tests for Pending→removed, Failed→`rm_not_saved`, and two removals in a row.

[minor] crates/vr-ide/src/ssh_conn/actions.rs:649-659 — S5 loses vr-ide's own detail when Details is queued behind another dialog (dev's known limit 1)
Scenario: `show_details` queues S5 because another dialog is open. Only `app.dialog` is edited, so the queued S5 opens without the HelperFailed/OtherWindow detail (D-SSH2-29). Reachability is low: the explorer is behind a modal.
Fix cost: (a) pass the extra line into `ssh_dialogs::show_details` (touches ssh_dialogs.rs, one parameter), or (b) also edit the queued entry. The leader decides.
Dev's known limit 2 (the question of attempt n is left open when n+1 starts) is acceptable. `on_question` and `answer_host_key` refuse an answer whose attempt number is stale, and the next ask replaces the dialog. Not filed.

[minor] crates/vr-ide/src/ssh_conn/actions.rs:221-248 — two rows with one id
Scenario: connected entry, its store line made invalid on disk. `set_entries` keeps the live view, and `invalid` also lists the id. Two rows then carry `SshRowKind::Connection(id)`, and the cursor or requests can hit the wrong one.
Fix: skip invalid ids that the registry list already shows.

[minor] crates/vr-ide/src/ssh_conn/actions.rs:692-705 — BASE-16: the save loop repeats `remote::lifecycle::answer_leave`'s Save All loop
Fix: extract the shared "save the docs of a place → Saved/Pending/Failed" helper into remote/lifecycle.rs and use it in both places (next task touching that file).

Judged and fine: `run`, `route`, `answered`, `state_changed` and `own_detail` have no wildcard. The tick order matches the brief. The D-SSH2-45 retry runs only from Connect, Retry, Test, Saved and Remove, once per window (`pending_tried`). In the 20-pass start test, `actions::tick` makes no keyring call and no `plan`. SEC-S2-17 is gated twice (Grants `user_started` at askpass.rs:398 and `asked_by_user`). The World::tick change hides no ordering bug: production runs registry → lifecycle → actions, and actions only drains events and re-syncs entries from the file the World leaves empty; actions_tests drive the full `ssh_conn::tick`. Events for a closed or absent dialog are either queued (`is_asking`) or answered with a refusal. The concurrent pending retry and `lifecycle::remove` both write under the store's flock. A reload while a form edits the same entry is safe: `set_entries` skips views with an attempt and drops a held secret on a binding change.

## Files read
- crates/vr-ide/src/ssh_conn/actions.rs (whole, new), actions_tests.rs (setup + tests), mod.rs, lifecycle.rs (diff + remove 143-203), lifecycle_tests.rs (diff), session.rs (diff)
- callers/callees: registry.rs (busy 144, set_entries 396-441, on_question 725-760, secret question 855-880, connect_with 1088-1130, retry 1215-1253, answer_secret 1405-1433), askpass.rs 385-410, store.rs (Refused 74-93, read 453-493, lock grep), secret_store.rs 180-208, explorer.rs set_ssh 1805-1815, explorer_ssh.rs 40-60, ssh_dialogs.rs RemoveFacts 162-171, remote/lifecycle.rs counts/answer_leave 473-654, remote/forget.rs 205-260, ssh_form.rs (binding_changed grep)
- spec AC-1…AC-12 l.31-55; threat model SEC-S2-9/10 l.165-186, SEC-S2-17 l.226-242, SEC-S2-23 l.272-290; UI spec flows l.106-123, S7 l.664-706; decisions D-SSH2-27a/28/29/32/42/45/48/49/50; user-rules USER-13/21/22; dev notes l.133-253

## Rule check S2-19a
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | `show_section` sets the view every pass; the_rows_follow_a_store_written_by_another_window |
| AC-2 | pass | Add→form, Saved→reload+cursor+notice (actions.rs:400-411; test a_saved_entry_…) |
| AC-3 | pass | Connect→`registry::connect(User)`; keyring read is the registry's worker |
| AC-6 | pass | Rejected/KeyringLocked/Mismatch told once per state (state_changed; a_failure_is_told_once_per_state) |
| AC-11 | fail | entry + secret + held secret go; recovery copies of a disconnected entry neither deleted nor disclosed (finding 2) |
| AC-12 | pass | restore count via load_saved_connections; rows Idle; nothing connects without a click |
| SEC-S2-10 | pass | order by `lifecycle::remove` (D-SSH2-42: entry first, refused write changes nothing); pending ids retried at the first user action (D-SSH2-45), test with Connect |
| SEC-S2-17 | pass | Grants refuse non-user host keys (askpass.rs:398); actions gate `asked_by_user` + test with positive control |
| SEC-S2-23 | pass | 20 passes → 0 keyring calls, 0 plans; lifecycle start test asserts empty calls and pending kept; mutation turned both red (notes) |
| USER-13 | pass | code picks every step (S8 or direct, save-then-remove, withdraw, sort, refusals) |
| USER-21 | pass | test data host.example, /home/user, web-prod/db-prod (UI spec placeholders) |
| USER-22 | n-a | nothing removed |
| REAL | pass | real store file, registry, dialogs, form; only ssh backend and keyring faked |
| BASE-3 | pass | red 18 failed/3 tightened, green 21 (notes l.150-153) |

CHANGES_REQUESTED

## Re-check fix round 1
Diff: `git -C .worktrees/s2-19a diff 93c8b885 0f62153e` (actions.rs, actions_tests.rs, remote/forget.rs, remote/lifecycle.rs, commands/ssh_dialogs.rs).

| Finding | Status | Evidence |
|---|---|---|
| 1 [major] refused mid-run hides live rows | fixed | `show_section` keeps `store_refused` and lists the views that are live, Connected or `busy()` (actions.rs:225-230). Edit of such a row while refused opens no form and gives the refused body (actions.rs:372-385). Tests a_store_refused_mid_run_*; mutants M1a and M1b red |
| 2 [major] AC-11 S7 silent on recovery copies | fixed (scope per leader) | `unmatched = connected.is_none() && forget::holds_ssh_copies(app)`. `lifecycle::remove` deletes nothing without a place, so "are kept" is true. Test remove_of_a_disconnected_entry_…; mutant M2 red |
| 3 [major] second Save All removal dropped | fixed | `removing: Vec`, one per id, each resolved in `finish_removing`. Tests for pending→removed, two in a row, failed→`rm_not_saved`; mutants M3a, M3b, M3c red |
| 4 [minor] S5 held without own detail | fixed | `show_details_with(.., own)` builds the line into the dialog, so a dialog held in the queue keeps it. `show_details` passes None, so other callers are unchanged. Test details_held_…; mutant M4 red |
| 5 [minor] two rows per id | fixed | invalid ids already listed by the registry are skipped (actions.rs:240-241). Test; mutant M5 red |
| 6 [minor] BASE-16 save loop | fixed | `rlife::save_unsaved`. answer_leave behaves as before: the same `mine` set, unmodified docs skipped, Saved→`go`, Pending→`leaving`, Prompted/Failed→return with nothing. Mutant M6 turned remote_lifecycle_tests::save_all_closes_… red too |

Stamp (mode, uid, ctime, ctime_nsec) gives no re-read loop. The check is rate-limited to once per `STORE_CHECK`, and it reloads only on a stamp difference. A read changes neither mtime nor ctime, so a re-read cannot trigger itself. One own write gives one reload. The new fields only add to the old ones, so a content change still changes mtime, len or ino, and nothing is missed. The `before`-stamp order (taken before the read) still catches a write that races the read on the next check.

S7 truth: the fact shown is true: copies are kept and nothing deletes them. The reason clause of `rm_unmatched` ("has not connected since it was saved") is false for an entry that connected in an earlier run. The leader moved the wording to S2-19c. The dev's notes carry the proposed text ("is not connected, so …"), and S2-19c must take it. This is not filed again here.

New issues: none. `own` is sanitized twice (own_detail, then show_details_with); this is harmless. In `finish_removing`, the job count is read once before the loop. That is correct: an entry still unsaved while no job ran before the loop has had its saves end.

## Files read (round 1)
- the round diff (5 files); commands/ssh_dialogs.rs ask_remove lines 725-760; i18n/ssh/{en,vi}_dialogs.toml:48 (`rm_unmatched`); dev notes "## Fix round 1"; qa-artifacts/S2-19a/mut.log (tail)

## Rule check S2-19a
| Rule | Result | Evidence |
|---|---|---|
| AC-1 | pass | section set every pass; refused row and live rows together (round 1 tests) |
| AC-2 | pass | unchanged from round 0 |
| AC-3 | pass | unchanged |
| AC-6 | pass | unchanged |
| AC-11 | pass | entry, secret and held secret go. S7 of an entry that is not up says its copies are kept (`rm_unmatched`). Copy deletion and the wording are in S2-19c (leader) |
| AC-12 | pass | unchanged |
| SEC-S2-10 | pass | `lifecycle::remove` order unchanged. A Save All whose save fails removes nothing (test). Pending retry at the first user action |
| SEC-S2-17 | pass | unchanged (Grants gate plus actions gate) |
| SEC-S2-23 | pass | the round adds no keyring call or spawn at start. `holds_ssh_copies` is one read of the recovery folder on a Remove click |
| USER-13 | pass | code decides refused-row content, queued removals, Edit refusal text |
| USER-21 | pass | round tests use host.example, /home/user and the UI spec placeholder names |
| USER-22 | n-a | nothing removed |
| REAL | pass | real store, real place jobs (`place_jobs::open_at`, `handle.cut()` to hold a server save) |
| BASE-3 | pass | first run: 4 of 8 tests red. 9 mutants each red, then restored (`cmp` equal) |

APPROVED

## Re-check fix round 2
Diff: `git -C .worktrees/s2-19a diff e2498e05 dd2b9276` (actions.rs 2 spots, place_audit_tests.rs MARKED row, reload_tests.rs ssh_guards rig).

**i18n literals (actions.rs:758-760).** Each arm now calls `app.t` with a literal key. The text is the same as before and the key scanner can see the keys. Agree.

**local-state marker (actions.rs:158, MARKED `("ssh_conn/actions.rs", "local-state", 1)`).** The call is `symlink_metadata` on `Store::new(app.state_dir).path()`, which is vr-ide's own store file under its state folder. It never touches a server path or a workspace path, so `local-state` is the right class. That is the same class store.rs and forget.rs use for vr-ide's own state files. The count of 1 matches the single marked line. Agree.

**reload_tests ssh_guards rig: I agree the oracle still catches every defect class it was added for (SEC-S2-22).**
- *Exec before the masters end:* the `AtExec::look` snapshot is taken at the exec, and `ended == started` is unchanged. `started == [100, 101]` still proves that both masters were up, and `window_up` still asserts that each `box{k}` reaches Connected. A rig that loses an entry fails there instead of passing silently.
- *Lock held:* `free` now checks the ids the store actually issued, which are the locks the attempts really took. Before, it checked the fixed `ConnId([k; 16])` values, which were only valid because the rig had set them by hand. The check is no weaker.
- *Control folder left:* `rig.state` is the same tempdir as `app.state_dir`, so `cm/` is the folder the attempts used. The store file and its lock file sit beside `cm/`, not in it. The assertion is unchanged.
- *Stuck supervisor bound:* the 15 s stall and the `< 10 s` bound are unchanged. The test still checks `ended == started`, `free` and an empty `cm/`.

**"An idle entry the store file does not list leaves the list" is correct product behaviour, not a defect hidden by the rig. I agree.**
- The registry's only source of entries in the product is the store file, read at start and again on each change.
- `set_entries` keeps every view that has an attempt or a live link, so a connection that is up never disappears this way.
- A refused store does not call `set_entries`, so a refusal never empties the list. Only a successful read that omits the id drops an idle row. That happens when another window removed the entry, which is AC-1's "rows follow the store" (the test the_rows_follow_a_store_written_by_another_window).
- A missing file reads as an empty list. That is also right: the file is the truth, and Store writes by atomic rename, so another window's write never leaves a moment with no file.
- The old rig only worked because it never wrote a store file. The new rig writes entries the way the product does.

New issues: none. The test data (box.example, dev, /srv/app, /home/user) is neutral (USER-21).

## Files read (round 2)
- the round diff; reload_tests.rs 1373-1392 and 1415-1515 (rig, AtExec, both guard tests); dev notes "## Fix round 2 (merge check)"

## Rule check S2-19a (round 2)
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-22 | pass | oracle unchanged at the exec: started [100,101], ended == started, every real id's lock free, `cm/` empty; stuck bound < 10 s kept. Ids now come from the store, so the lock check covers the locks that were really taken |
| BASE-25 | pass | i18n_tests and place_audit_tests were not weakened: the code was changed to satisfy them (literal keys, a real marker). The only test-side change is the one MARKED row with the correct class and count. The guard test's assertions are unchanged; only its setup now goes through Store::save and load_saved_connections |
| BASE-3 | pass | the 4 reds came from the merge check (MERGE-S2-19a/lib.log) and went green in fix2.log. No product behaviour changed, so no new test was needed |

APPROVED
