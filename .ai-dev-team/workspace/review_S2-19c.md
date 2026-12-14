# Review S2-19c (code + security, diff 69d648bb..c6dbc287)

## Findings

[major] crates/vr-ide/src/ssh_conn/actions.rs:846 (finish_removing → `leaving` stopped closure); test gap in flow_form_tests.rs:972 — S8 Save All whose server save fails has no test
Scenario: S8 Save All on a connected place, the place-job save fails or is refused → `finish_waiting` must keep the connection, show the warning `rleave.not_saved` and not show "Disconnected from". This is a new code path (D-SSH2-52 moved it from `answer_leave`/`leave_when_saved` into actions), and brief item (c) asks about it. The code looks right, but no test covers it: a mutation that swaps `stopped` for `lifecycle::disconnect` (which closes the place and loses the unsaved edits) passes all 19 tests. `s8_save_all_and_discard_…` covers only the save that works.
Fix: add `s8_a_save_all_whose_server_save_fails_keeps_the_connection` (the fake place fs refuses the write): still `Connected`, place open, doc still modified, `rleave.not_saved` among the notices, no `Disconnected from web-prod`; record the red proof under that mutation.

[minor] crates/vr-ide/src/remote/forget.rs:384 (`saved_holder`) / ssh_conn/actions.rs:882 — uncertain: copies used by another vr-ide window
Scenario: entry A is connected in window W2, or W2 has an open place on that server through an entry whose prefix was never saved. In W1, Remove of A sees no place (`place_of` is None), S7 lists A's copies and Remove deletes them. `saved_holder` sees only W1's `app.places`. The user saw the names in S7 and confirmed, so this is not silent data loss. It matches the old connected path (`holder`), which also checks only its own window.
Fix: treat the copies as `Kept` when another window holds A's connection id lock (the registry's IdLock that already drives `Fail::OtherWindow`).

[minor] crates/vr-ide/src/ssh_conn/flow_form_tests.rs:1224, :1347 — F14/F15 Esc tests check the state, not the row text
Scenario: the UI spec texts `! keyring locked · Retry` and `! saved password does not match · Edit` are not checked on screen. Only `ConnState::Failed{..}` is checked. The mapping from state to row text already exists and is tested elsewhere, so the risk is low.
Fix: also assert that `w.screen()` contains the `st_keyring_locked` / mismatch row text (any of its long, mid or short forms).

[minor] crates/vr-ide/src/ssh_conn/flow_form_tests.rs:989-995 — `closed` is built but not used in the assertion
Scenario: the negative check matches the English literal "SSH workspace closed". If the `rleave.closed` text changes, the check passes no matter what.
Fix: `assert!(!w.notices().contains(&closed))`, or check that the text starts with the part before `{target}`.

[minor] crates/vr-ide/src/ssh_conn/store.rs:691 — a `[recovery]` value that is not a string refuses the whole list
Scenario: a hand-edited `"<id>" = 5` makes `toml::from_str` fail → `Refused::NotValid` → no rows, Add off. A string of the wrong shape is ignored, as designed. The file can only reach this state by hand, and it matches how strictly `port` types are read today.
Fix (optional): read the table as `BTreeMap<String, toml::Value>` and keep only strings that pass `prefix_ok`.

## Judgements on the brief's questions
- (a) Deletion happens only after `lifecycle::remove` returned Ok (actions.rs:888). Only the listed files are deleted, and only if they still match `-<prefix>@` and are this user's regular files (`delete_listed`). A copy created after the listing is never touched. The holder is checked again at deletion time. If the entry connected in the meantime, the listed copies are dropped (`place_of` filter). Two entries with the same prefix → kept. A place whose server is unknown → kept. `prefix_ok` accepts exactly what `recovery::clean` + `place_prefix` produce. The install id is never stored, only its FNV hash inside the prefix. An old file loads unchanged (`serde(default)`, the table is not written when empty). The place's install id is known when the prefix is saved (`refill_ssh`/insert take it from `remote.info()` before `Connected`).
- (b) `cancelled_as` is set only on the `Started::User` arm for Locked / KeyringAfterMismatch. It is cleared by `stop()`, by a typed answer, and by a test's cancel. A test whose form closes still returns early on `form_gone`. Deviation 2b is correct: `Started::User` attempts come only from actions Connect/Retry. No `Started::Automatic` attempt is built outside tests, and that arm refuses with a verdict (it was already Failed). So an automatic reconnect does not change. A user connect whose S9 is not shown now shows the UI spec's failed row instead of a silent Idle.
- (c) Save All saves first, then `lifecycle::disconnect` → `Disconnected from <name>`. A pending save waits in `leaving` (deduplicated per id). Discard writes the recovery copies with the place prefix (`keep_discarded`, as before), then disconnects. The saved entry is not touched by S8.

## Files read
- $TEAM_WS/qa-artifacts/_briefs/S2-19c-verify.txt, common.txt, S2-19c.txt; $TEAM_WS/04_dev_S2-19c.md
- diff 69d648bb..c6dbc287 (all 9 files); flow_form_tests.rs:972-1354
- context: ssh_conn/registry.rs (on_keyring, outcome, finish/finish_test, stop, cancel_test, connect paths), ssh_conn/actions.rs (route, asked_by_user, user_started, ask_remove), ssh_conn/lifecycle.rs:95-200, remote/forget.rs (holder, copies, copies_with_prefix), remote/lifecycle.rs (answer_leave, save_unsaved), recovery.rs (place_prefix, clean), places.rs:345-370, place_jobs.rs:730-756, app.rs keep_discarded, ssh_conn/store.rs FileData/FileEntry/read
- $TEAM_WS/02_ui-spec-ssh2.md F1-F3, F11-F15, S7; $TEAM_WS/02_threat-model-ssh2.md SEC-S2-10, SEC-S2-23; $TEAM_WS/decisions.md D-SSH2-51..58

## Rule check S2-19c
| Rule | Status | Evidence |
|---|---|---|
| AC-1 | pass | f1_add_… (`+` → S3 → row with the cursor, `Saved web-prod`) |
| AC-2 | pass | f1_add_…, f3_test_connection_… (Testing… → ✓ text, nothing saved) |
| AC-3 | pass | f14_a_secret_the_keyring_lacks_… (one keyring Get, S9 answer reaches the master); f14_a_locked_… Esc → Failed{KeyringLocked} |
| AC-6 | pass | attempt_tests.rs:963 now Failed{SecretMismatch(Password)} (D-SSH2-58); one-secret-per-attempt test unchanged |
| AC-11 | pass | f12_remove_of_a_disconnected_… (entry, both secrets, own copy only; other server's and local copy stay); f12_… connected; f2_edit_… |
| SEC-S2-10 | pass | actions.rs:882-893 order (entry out, then copies); forget.rs `delete_saved_copies` checks again and deletes only listed files; f12_copies_another_entry_… (shared/none/bad kept). Cross-window gap: minor finding 2 |
| SEC-S2-23 | pass | no store, keyring or ssh call added at start: prefix written only when a connection is up (actions.rs:190), read only by S7 |
| USER-13 | pass | code decides delete/keep (`saved_copies`, re-check at deletion); the user only confirms S7 |
| USER-21 | pass | test literals: host.example, 192.0.2.10, web-prod, db-prod, project-a, /home/user only |
| USER-22 | pass | old rm_unmatched text replaced in en and vi; nothing of the old text is kept |
| REAL | n-a | backend flows on the fake backend; S7 text fit checked by s7_kept_copies_line_fits_80x24_in_vietnamese (UI design QA is qc's) |
| BASE-3 | pass | f14/f15 red before the registry change (notes, Continue 1); mutations M1-M13 red. Gap for the S8 failed-save path: major finding 1 |
| BASE-16 | pass | `delete_listed` shared with `delete_recovery`; `place_docs` and `finish_waiting` shared; World rig copied per D-SSH2-55 (deferred shared rig) |

CHANGES_REQUESTED

## Re-check fix 1 (diff c6dbc287..cce71fe1)

| # | Finding | Result | Evidence |
|---|---|---|---|
| 1 | [major] S8 failed save untested | fixed | flow_form_tests.rs `s8_a_save_all_whose_server_save_fails_keeps_the_connection`. Inline case: the save's own error is told. Queued case: `place_jobs::hold` makes the save wait in `leaving`, then `finish_waiting` tells `rleave.not_saved`. Both then check Connected, place open, doc still modified, file unchanged, no "Disconnected from". Red under M14 (stopped → disconnect). Read-only perms follow the pattern of workspace_tests/desktop_tests; the CI runner is not root |
| 2 | [minor] copies of an entry up in another window | fixed | forget.rs `entry_lock` = non-blocking `attempt::lock_id`. It is taken in `saved_copies` (S7) and again in `delete_saved_copies`; if it is not free, the copies are kept and the kept line or notice is shown. The guard is bound as a named `_held` / `_free` (not `_`), so it lives through the deletion and drops at scope end. `IdLock::drop` unlocks before close, CLOEXEC. Test `f12_copies_of_an_entry_up_in_another_window_are_kept` covers both moments; red under M15 |
| 3 | [minor] F14/F15 row text | fixed | `World::status_line` uses the explorer's own `status_forms` + `pick_status` at the drawn width. The F14 line starts with `row_keyring_locked`, the F15 line with `row_mismatch` or `row_mismatch_short`, and each line is also checked on the 80×24 screen |
| 4 | [minor] `closed` unused | fixed | `assert!(!w.notices().contains(&closed))` |
| 5 | [minor] non-string `[recovery]` value refuses the list | fixed | store.rs `text_values` keeps only `toml::Value::String`. The new "number" case loads the file and reads no prefix; red before the fix |

Point (2) questions:
- Race with this window's own Connect: none. The probe and Connect both run on the UI thread, and the lock is dropped before the function returns.
- An attempt or test of this entry in this window holds the lock, so the copies are kept. This only errs on the safe side.
- No lock stays held after Remove. The only leftover is an empty private file `ssh-locks/<id>`, which any connect of an id already leaves. Not a finding.
- A connect started in another window during the probe (one directory read at S7, one deletion loop at Remove) gets `OtherWindow` for that instant. Retry works and no data is at risk. Note only.

Deviation 5 (rm_unmatched "not connected in this window"): accepted. The kept line now also covers an entry up in another window. The vi text fit is checked by `s7_kept_copies_line_fits_80x24_in_vietnamese` and the ssh_dialogs tests (notes: 40 passed).

New issues: none.

Files read (round 1): the diff c6dbc287..cce71fe1 (6 files); $TEAM_WS/04_dev_S2-19c.md "## Fix round 1" and "## New states (round 1)"; ssh_conn/attempt.rs:511-568 (`IdLock`, `lock_id`); .github/workflows/test.yml (runner).

### Rule check S2-19c (re-check)
| Rule | Status | Evidence |
|---|---|---|
| AC-1, AC-2, AC-3, AC-6, AC-11 | pass | unchanged from the first review; F14/F15 now also checked by row text |
| SEC-S2-10 | pass | deletion still only after the entry is gone; the other-window gap is closed by `entry_lock` at S7 and at deletion |
| SEC-S2-23 | pass | the probe runs only at S7 and Remove (user actions); nothing at start |
| USER-13 | pass | code decides whether to keep or delete (lock, holder, prefix) |
| USER-21 | pass | new test literals: host.example and web-prod only |
| USER-22 | pass | rm_unmatched replaced in en and vi, no old text kept |
| REAL | n-a | backend task; S7 vi fit is tested |
| BASE-3 | pass | new tests red before the fix (F2, F5) and under M14 and M15 |
| BASE-16 | pass | reuses `attempt::lock_id`, `status_forms`/`pick_status`, `place_jobs::hold` |

APPROVED
