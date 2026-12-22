# Review FIX5-SAVE (commit 30742e52, parent faa3d402)

**Verdict: APPROVED**

No blocker or major comes from this diff. F1 is major but older than the task (same line in the parent, fs.rs:839), so it is listed apart from the verdict: the leader decides whether it becomes its own task. Read only: nothing was built or run; test results are the developer's logs.

fs.rs = crates/vr-remote/src/fs.rs, place_jobs.rs = crates/vr-ide/src/place_jobs.rs, all at the reviewed commit.

## Findings

### Older than this task
[major] fs.rs:943 — F1: a save sent again moves the known version of a file whose tab does not hold that text, and nobody tells the tab (known limit 3)
Scenario: type "two", save, the link drops ("not saved"), undo: the tab is clean and shows "one". Reconnect: the lost save lands, the server has "one two", `set_token` makes that the known version. `changed_docs` left the file out and no event follows. The tab stays clean with the old text; every later check says in sync; closing asks nothing. The next save silently replaces the other text.
The same state follows when: the file was read again before the resend (`reread` is set, but fs.rs:905-918 still sends the save the user reloaded away); or the lost save was a restore from Changes or a Save As over a file open in another tab.
Older: yes. In this diff, `check_doc` (fs.rs:1485) also answers in sync for a clean tab before the resend, where the parent reloaded it. That is rare (an event for the file inside the window) and ends in the same state, so it is not counted separately.
Fix: (a) report the paths sent again to the app; a clean tab reloads, a modified one stays as it is. (b) Drop a `reread` lost save instead of sending it. (c) Let `recheck_at` tell `check_doc` whether the tab is modified, and answer in sync for a lost save only then. (a) alone covers the main case.

[minor] fs.rs:535 — F2: a rename leaves the lost save under the old path (known limit 2)
Scenario: the save landed, the link dropped, reconnect, the file is renamed before the resend, save: "changed on the server" about the user's own text. No text is lost.
Fix: move the `lost` entries in `move_docs`, under the turns of both paths, taken one after the other.

[minor] place_jobs.rs, `finish_save` (disconnected arm) — F3: after a lost "Keep mine" the next save asks again (known limit 4)
Scenario: the answer of "Keep mine" is lost; after the reconnect the save is on the server, but the tab still carries the changed mark, so the question opens about the user's own save. No text is lost.
Fix: clear the mark with the event of F1 (a) when the sent bytes are this tab's.

### In this diff
[minor] fs.rs:519 — F4: `is_lost_save` does not know which document made the lost save
Scenario: tab B is saved as /a, which tab A has open; the answer is lost but the bytes landed. In the window, a plain save of tab A replaces them unasked; the parent asked. Not a foreign change, and tab B still has its text; once the resend ended the parent did the same. The comment "the document's text builds on" is not true here.
Fix: mark a lost save whose target is not the document's own path, and treat it like `reread` in `is_lost_save`.

[minor] crates/vr-remote/tests/reconnect.rs:532 (deadline at :361) — F5: `lose(landed = true)` passes only if the helper finishes the write within the client's 3 s
Scenario: a CI runner whose fsync takes longer: the client cancels the save, it never lands, the test fails after 20 s with "did not land in time".
Fix: give the landed case a place with a long deadline; the kill ends the wait, so it costs no time.

[minor] fs_conformance.rs — F6: no test puts a foreign change between the hash of the landed save and the second try
Scenario: the code is right (the second write names the hashed token, the helper refuses, the loop ends in the question), but a later change of the loop would pass every test.
Fix: on the fake helper, answer the hash with the lost save's token and the second `Write` with `Conflict`, then the hash with other bytes; expect `ChangedOnDisk` and no third `Write`.

[minor] $TEAM_WS/qa-artifacts/FIX5-save/fs.rs.good — F7: a source copy lies in the artifacts (BASE-46)
Fix: delete it; the commit holds the same file.

[minor] $TEAM_WS/04_dev_FIX5-save.md — F8: the notes say all readers were searched but have no `## Readers` table (BASE-47)
Fix: add it; my own search found no wrong reader (question 5).

## Answers to the brief
1. **Data safety.** No order found in which foreign bytes are replaced unasked. Every write names one exact version and the helper compares again under the folder lock.
   - Foreign write that restores the lost save's bytes: replaced unasked, but those bytes are the user's own, so nothing is lost.
   - Foreign change between the hash and the retried save: refused by the helper, then asks.
   - Foreign write that puts the old bytes back before the resend: the lost save lands over it. Same bytes the user last saw; older rule of the helper.
   - Second drop: the newest bytes stay in the list, or in the modified tab when they were not sent completely.
2. **One at a time.** No deadlock: no thread takes two turns, and no other lock is held while waiting.
   - Every request under a turn has a deadline (`push_bulk`, `recv`, `call`); a drop or window close ends the session, so the holder fails and frees the path, also on a panic.
   - Worst wait of a user save with default deadlines: about 48 s for a small file (write 11 s, hash 26 s, write 11 s), on its job thread. The UI thread never takes a turn.
   - Order: the app runs one job per path, so at most one job competes with the supervisor; either order is right.
   - Symlink or second path: separate turns, but the compare-and-swap still refuses the older write. Save As: the turn is the target's, the only path written.
3. **An entry that stays.** Yes: after a time-out on a link that stays up, or a passing failure of the resend, until the next save of the path or the next reconnect. As before. Nothing shows or blocks: no quit question or row state reads the list. Memory: one save per path (at most 16 MiB) and 16 hashes.
4. **Known limits.** All four are older. 1: minor; it needs a helper still finishing a write after reconnect, undo and save, and the tab then reloads visibly. 2: minor (F2). 3: major (F1), and "as before" is not exact for `check_doc`. 4: minor (F3).
5. **Readers of `lost_saves()`.** Only tests read it; vr-ide code has none. flow_err_tests.rs:1410, 1437, 1450, 1485, 1505, e2e_drop.rs:451, 461 and all uses in fs_conformance.rs and reconnect.rs hold. The count reaches 0 just before the token is set, but a following save waits for the turn, so no test can see that gap.
6. **Tests.** They prove the behaviour: 7 failed before the change, 5 mutations were each caught. No pass depends on a fixed sleep; the 300 ms at reconnect.rs:790 only gives a wrong order time to show. Weak spots: F5, F6.

## Files read
| File | Read |
|---|---|
| crates/vr-remote/src/fs.rs | read |
| crates/vr-remote/tests/fs_conformance.rs | read (whole diff, the save tests around it) |
| crates/vr-remote/tests/reconnect.rs | read (whole diff, the harness it uses) |

Followed for contracts, in parts: vr-remote supervisor.rs, remote.rs, session.rs, watch.rs, tests/e2e_drop.rs; vr-server fs_write.rs; vr-ide place_jobs.rs, changes.rs, app.rs, commands/file.rs, remote/lifecycle.rs, ssh_conn/flow_err_tests.rs; vr-core document.rs.

## Rule check TFIX5-SAVE
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 3 files, every hunk serves the lost save |
| BASE-2 | pass | no public signature, request or answer changed |
| BASE-6 | pass | `rule-checks.sh comments` on the 3 files: `BASE-6 ok` |
| BASE-7 | pass | one commit, author mvanvu, English, no attribution, 3 task files |
| BASE-8 | n-a | no manifest or lockfile changed |
| BASE-9 | pass | no new input; bytes and hashes are not logged |
| BASE-12 | pass | the commit touches this repository only |
| BASE-16 | pass | `send_write`, `hash` and the test harness reused; no per-path lock found in vr-remote |
| BASE-20 | pass | the list emptying it removed has no other reader |
| BASE-21 | pass | logs hold test names and fixture text only (summary and failure lines read) |
| BASE-22 | n-a | no key, variable or route added |
| BASE-23 | pass | plain save, Keep mine, Save As, check, open, reload and resend go through the turn or `note_read` as needed; gap for another document's Save As: F4 |
| BASE-25 | pass | `rule-checks.sh guard-line`: ok; clippy.log ends in "Finished" |
| BASE-32 | pass | D-FIX5-4, 6, 7: consent, target of the reconnect and waiting saves unchanged |
| BASE-35 (USER-13) | pass | code decides whose version it is; the user is asked only about foreign bytes |
| BASE-35 (USER-21) | pass | neutral names only, checked by reading; no private-terms list was found to search with |
| BASE-42 | pass | no parallelism or time-out setting changed; F5 is a slow-runner risk of the existing 2 s test deadline |
| BASE-45 | pass | the brief names no `AC-n`; its expected behaviour follows D-FIX5-7 |
| BASE-46 | fail (minor) | sha256 of fs.rs in the commit equals the tested one (506fa8e1); source copy in the artifacts: F7 |
| BASE-47 | fail (minor) | no `## Readers` table: F8; own search found no wrong reader |
| BASE-56 | pass | one lock type, two fields, no option |

APPROVED


## Re-check round 1 (16f3b683)

**Verdict: CHANGES_REQUESTED** (one major, F9). Diff 30742e52..16f3b683, 11 files. Read only: nothing was built or run; F9 and F10 come from reading the code, test results from the developer's logs. Line numbers are those of 16f3b683.

### Findings
[major] crates/vr-remote/src/fs.rs:1510 and :947, crates/vr-remote/src/supervisor.rs:615 — F9: two orders still end in the state of F1: a clean tab with the old text, the lost save on the server, and nobody told (BASE-32, D-FIX5-9)
Scenario A, no reconnect: "one" is open; type "two", save. The helper renames the file, but the answer takes longer than the 11 s deadline (slow directory fsync; the link is killed only after 15 s of silence, so it stays up). The tab says "not saved". The watcher event queues a check behind the save job; the tab is modified, so `check_doc` answers in sync (:1510) and says nothing more. Undo: the tab is clean and shows "one", the server has "two one". No resend follows on a live link, so no `SavesResent`; closing asks nothing. Before this task the same check marked the tab and asked.
Scenario B, after a reconnect: the save landed, the link dropped, undo, reconnect. The resend fails for another reason than a conflict: a full disk or an unwritable folder (the helper makes its temp file before it compares the bytes, fs_write.rs `write`), or a time-out on a link that then stays up. supervisor.rs:619 only logs it; `changed_docs` left the file out because "its resend reports its own conflict". Same clean, stale tab. With a lasting error the entry is dropped too, so the next save asks about the user's own text.
No foreign bytes are lost; it is the end state F1 was rated major for.
Fix: (a) in `check_doc`, when the file has the bytes of an own lost save, that is the lost answer: set the token, take the entry off the list (keep it when the bytes are one of `older`), and emit `SavesResent` with that sha256; `saved_late` then makes an undone tab read as modified. (b) In `resend`, after any error but a conflict, hash the file once; when it has an own lost save's bytes, return that token as `Ok`, so the supervisor and `open_doc` both tell it (the sha256 told must be the token's, not `l.sha256`).
Tests: a save that lands and times out with the link up, event, undo → the tab reads as modified; on the fake helper, the resend answered with `RpcError::Io` and the hash with the lost save's token → told as `Own`.

[minor] crates/vr-ide/src/place_jobs.rs:535 — F10: `saved_late` clears the "deleted on the server" mark
Scenario: a.txt and a second file have lost saves. a.txt is sent again, then someone deletes it while the second one is still being sent. The tab is marked deleted and the question opens; `SavesResent` arrives after it, `mark_saved_at` sets `InSync` and only `ChangedOnDisk` is put back. After "Keep" the tab reads as saved and in sync although the file is gone. An ordinary saved tab closes without a question here too; what is wrong is the mark.
Fix: when the state was `DeletedOnDisk`, keep it and start `recheck_at` for the path (it clears the mark if the save did recreate the file).

[minor] crates/vr-ide/src/place_jobs.rs:1778 — F11: no test covers the new `read_own_save` branch of `recheck_at`
Scenario: `lost_save_typed_into_while_the_reload_runs` covers the same rule in `reload` only; without the branch here a tab typed into during that read is marked changed and asks about the user's own save, and every test passes.
Fix: the undone case of `lost_save_seen_by_a_check_before_the_resend`, typed into while the check's read is held.

### Earlier findings
| Finding | State |
|---|---|
| F1 | mostly fixed: resend, undo before and after, typed over, late failure of the save, second drop, foreign text during the reload all trace right; the two orders of F9 remain |
| F2, F3 | open on purpose (D-FIX5-11), not asked for |
| F4 | fixed: `own` is set from the document's path in `commit`; other saves are `Resent::Other` and leave the token |
| F5 | fixed: the landed case waits 20 s, the kill ends it |
| F6 | fixed: the test sees the second `Write` name the hashed token, and the mutation fails it |
| F7 | fixed: fs.rs.good is gone (fs.rs.copy left alone, as told) |
| F8 | fixed: the table is there; its `check_doc` row misses F9 |

### Answers to the brief
1. **Foreign change overwritten unasked: no order found.** Every write names one exact version and the helper compares again under its folder lock. The known version moves only to bytes the tab takes, to the user's own save, or with a "changed" mark when the tab does not take them. Foreign write before the resend: refused, told, the tab asks or reloads. Between hash and second write: refused, asks. During the automatic reload: a clean tab shows it, a typed one asks. After the resend but before the app hears of it: the check marks the tab and `saved_late` keeps that mark. Save As of another tab: never taken as own. As before: a foreign write that puts back the exact old bytes, or the exact bytes of the lost save, is replaced; the late write of a dropped helper (developer's known limit) stays.
2. **Text dropped: no order found** in which saved text goes silently. The entry leaves the list only after an answer, a newer save, a read the opener gets, or the user's reload. If the resend meets a foreign change, the text stays in the tab, or was undone or discarded by the user. **Clean tab that differs: yes, F9.**
   For the leader, a result of D-FIX5-10 and not a finding: after "Discard" on a tab whose save failed, opening the file again sends that save.
3. **`recheck_at`: no repeat, no starvation, no stale answer acted on, apart from F9.** One check starts at most one `reload`, and a reload starts no check. A deferred one runs once, when no earlier job shares the path, and is then not blocked. The answer is used only if the document, path and revision still match; else the tab is marked, or its own save is recognised. Text undone during the check: `SavesResent` waits for the job and corrects it after a reconnect, but not without one (F9 A).
4. **Locks and waits: no deadlock, no endless wait.** A thread holds one turn; `resend`, `read` and `hash` take none. `lost`, `docs`, `media` and the turn table are never held together, and none during a request; `emit` runs outside a turn. Every request has a deadline and a drop ends it; the turn is freed on drop, also on a panic. `open_doc` holds a turn longest: write, hash, write, read, each with its own deadline. The UI thread takes no turn; it waits at most `JOB_WAIT` (300 ms) per file as before, and hashes bytes only when a tab was typed into during a read.
5. **`fs_conformance.rs` max-file test: as strong as before.** Only a bounded wait (30 s) for the state to leave `Connected` was added; the exact `Failed(Protocol(OverDataLimit { stream }))` is still asserted, and `Session::end` does fail its calls before it tells the watchers. The log shows the old race (1 of 240) and 960 good runs after.
   `lost_save_is_not_taken_for_own_once_the_file_was_reloaded` replaces the "read again" test because D-FIX5-10 changed what an opening does; the `ChangedOnDisk` check stays.
6. **`media_reconnect_tests.rs`: not weakened.** Wider visibility, `relaunch` split into `launch` with its state check kept, and a gate for the supervisor that does nothing unless `hold_restore` was called. No assertion changed.

### Files read
| File | Read |
|---|---|
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/lost_save_tests.rs | read |
| crates/vr-ide/src/media_reconnect_tests.rs | read (whole diff) |
| crates/vr-ide/src/place_jobs.rs | read (whole diff, the jobs, save, open and reload code) |
| crates/vr-ide/src/remote/lifecycle.rs | read |
| crates/vr-remote/src/fs.rs | read (whole diff, all save, open and check code) |
| crates/vr-remote/src/remote.rs | read |
| crates/vr-remote/src/supervisor.rs | read |
| crates/vr-remote/tests/fs_conformance.rs | read (whole diff) |
| crates/vr-remote/tests/reconnect.rs | read (whole diff) |

Followed in parts: vr-remote session.rs, watch.rs; vr-server fs_write.rs, dispatch.rs; vr-core document.rs, history.rs; vr-ide changes.rs, commands/file.rs.

## Rule check TFIX5-SAVE round 1
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | every hunk serves F1, F4-F6 or D-FIX5-10; the one other edit (max-file test race) is named in the notes |
| BASE-2 | pass | no vr-proto change; `RemoteEvent` and `resend_lost_saves` are used in the workspace only |
| BASE-3 | pass | r1-red-remote.log, r1-red-ide.log, r1-red-check.log and the mutation logs show the failures; gap: F11 |
| BASE-6 | pass | `rule-checks.sh comments` on the 11 files: `BASE-6 ok` |
| BASE-7 | pass | one commit, author mvanvu, English, no attribution |
| BASE-8 | n-a | no manifest or lockfile changed |
| BASE-9 | pass | no new input; neither bytes nor hashes are logged |
| BASE-12 | pass | the commit touches this repository only |
| BASE-16 | pass | `send_write`, `hash`, the notice text and the test harness reused; no other sha256 helper in vr-ide code |
| BASE-20 | pass | `reread` and `note_read` have no reader left |
| BASE-21 | pass | logs read (result and failure lines) hold test names and fixture text only |
| BASE-22 | n-a | no key, variable or route added |
| BASE-23 | fail (major) | drop, resend, open, both reloads, Save As covered; a save lost without a drop and a resend that fails are not: F9 |
| BASE-25 | pass | r1-clippy.log ends in "Finished"; `sha256sum -c r1-sha.final`: all 11 files OK at 16f3b683; format check is the notes' claim |
| BASE-32 | fail (major) | compared: D-FIX5-4, 6, 7, 10, 11 kept; D-FIX5-9 ("never silently differ") broken by F9 B |
| BASE-35 (USER-13) | pass | code decides whose version it is; the user is asked only about foreign bytes, except the known F2, F3 and F9 B |
| BASE-35 (USER-21) | pass | neutral names only, checked by reading |
| BASE-42 | pass | no parallelism changed; test waits bounded by 20 to 30 s; r1-repeat.log 15 of 15 ok |
| BASE-46 | pass | r1-sha.before and r1-sha.final differ in fs_conformance.rs only, which ran again after (r1-whole-repeat.log, 68 passed four times) |
| BASE-47 | fail (minor) | `## Readers` is there; its `check_doc` row says fixed, but no one tells the tab: F9 A |
| BASE-51 | n-o | fs.rs.copy is left because its removal was refused (BLOCKED-STEP); the source files match the tested hashes |
| BASE-56 | pass | one field on the lost save, one on the tab, one event; no option |

CHANGES_REQUESTED

## Re-check round 2 (47f57419)

**Verdict: APPROVED** (no blocker or major, one minor: F12). Diff 16f3b683..47f57419, 8 files. Read only: nothing was built or run. The orders come from reading the code, test results from the developer's logs. Line numbers are those of 47f57419.

### Findings
[minor] crates/vr-ide/src/lost_save_tests.rs:124 — F12: the timed-out tests give every request of their window only 2 to 3 s (BASE-42)
Scenario: `timed_out` builds its window with a base deadline of 2 s, so a write has 3 s (2 s + 1 s per started MiB). That limit also holds for the writes that must succeed: `saves_unasked` after `heal()`, and the resend of a.txt in `lost_save_of_a_file_deleted_since_keeps_the_deleted_mark`. A CI runner whose disk stalls for more than 3 s on fsync fails these three tests although the code is right. The other waits of the file allow 30 s.
Fix: raise the base (5 s costs about 3 s more for each of the 8 windows), or keep 2 s when the loaded repeats of `r2/repeat.sh` pass. I have not seen their result. It does not block.

### Earlier findings
| Finding | State |
|---|---|
| F9 A | fixed: a save of the tab's own file that times out leaves the tab modified at every text, whether the undo comes before the time-out, before the check or after it. No check or event is needed for that |
| F9 B | fixed: every resend error but a refusal is followed by a hash. With the save's bytes it is told as landed; else the entry stays, the tab is modified and the file is checked |
| F10 | fixed: the "deleted" mark is put back, and a check clears it only when the file is there. An undone tab then reads as modified instead of reloading, so the difference shows |
| F11 | fixed: `lost_save_typed_into_while_a_check_reads_it_keeps_the_typed_text`, red without the branch (mut1.log) |
| F1 | fixed with F9 |
| F2, F3 | open on purpose (D-FIX5-11) |

### Answers to the brief
1. **Clean tab that silently differs: no order found.** Traced: time-out, landed or not, undone at each point; time-out, then drop; drop, then a resend that is refused, not answered or cut again; hash failing after the resend; an older lost save that landed; another tab's Save As; an answer that waits behind a newer save. While the link is down an undone tab can still read as clean; the next reconnect settles it (D-FIX5-9).
2. **"Saved nowhere".** A save that works, a read the tab takes, or a resend told with its sha256 ends it. It does not end by a check that finds the old version, on purpose, as the save may still land. So a save whose upload never finished stays marked at the old text until the user saves or reloads: one needless question.
   Readers opened: close, quit, save all, workspace switch, leaving a place, recovery and `keep_discarded` ask or keep the text, as for any changed tab. An external change marks and asks instead of reloading. Undo to the old saved text reads as modified, as intended. `u64::MAX` is only compared in `is_modified`. The "changed" and "deleted" marks survive it.
3. **Kept entry.** Sent once per reconnect, and once when the file is opened; no loop of its own. One entry per path, at most 16 older hashes. Every send names the version the tab had, or bytes of the user's own older save, and the helper compares again under its folder lock, so a foreign change is refused, told, and the entry goes. A save that works or the user's reload drops it.
   Note, not a finding: when its folder is taken out of the workspace, the entry (at most 16 MiB) now stays until the place closes; before, the first failed resend dropped it.
4. **Extra hash.** Only the turn of that one path is held: no `lost`, `docs` or `media` lock, and the UI thread takes no turn. A link that is down fails the hash at once. On a live link whose disk hangs, each lost file can hold `Reconnected` for up to 26 s more (10 s + 1 s per MiB of the 16 MiB cap), as the hashes of `changed_docs` already could. A silent link is cut after 15 s.
   A resend cut by the link is told by the next reconnect. If only the hash is cut, `None` is told, and the next reconnect settles the tab.
5. **`None` readers.** lifecycle.rs:216 passes it on; `saves_resent` handles it, also through `defer` (a newer save that worked meanwhile has emptied `unanswered`, so the tab is not marked). No other reader outside the tests; `told_resent` in reconnect.rs is adapted.
6. **`media_reconnect_tests.rs`: no check weakened.** The default deadline equals the one of `RemoteFs::new`; `open_jobs` leaves the supervisor held; the rest is visibility. In reconnect.rs one assertion was added, none removed. Fixed time: F12 only.

### Files read
| File | Read |
|---|---|
| crates/vr-ide/src/lost_save_tests.rs | read (whole diff) |
| crates/vr-ide/src/media_reconnect_tests.rs | read (whole diff) |
| crates/vr-ide/src/place_jobs.rs | read (whole diff; save, reload, check and resend code) |
| crates/vr-remote/src/fs.rs | read (whole diff; all save, open, reload and check code) |
| crates/vr-remote/src/remote.rs | read (whole diff) |
| crates/vr-remote/src/supervisor.rs | read (whole diff and the restore step) |
| crates/vr-remote/tests/fs_conformance.rs | read (whole diff) |
| crates/vr-remote/tests/reconnect.rs | read (whole diff) |

Followed in parts: vr-core document.rs; vr-server fs_write.rs; vr-remote testkit.rs, watch.rs; vr-ide app.rs, app_workspace.rs, changes.rs, recovery.rs, commands/app.rs, commands/file.rs, commands/explorer.rs, remote/lifecycle.rs.

## Rule check TFIX5-SAVE round 2
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | every hunk serves F9, F10 or F11; the test harness edit outside the brief's list is named in the notes |
| BASE-2 | pass | no vr-proto change; `RemoteEvent::SavesResent` is matched in lifecycle.rs only |
| BASE-3 | pass | red-remote.log, red-ide.log and red-f10.log fail at the new assertions; F11 red by mutation (mut1.log); mut2 to mut4 red |
| BASE-6 | pass | `rule-checks.sh comments` on the 8 files: `BASE-6 ok` |
| BASE-7 | pass | one commit, author mvanvu, English, no attribution |
| BASE-8 | n-a | no manifest or lockfile changed |
| BASE-9 | pass | no new input; the new log path writes the error only, no bytes or hashes |
| BASE-12 | pass | the commit touches this repository only |
| BASE-16 | pass | `hash`, `recheck_at`, `mark_saved_at` and the fixtures reused; the `ReadOnly` guard is in two test crates that share no test module |
| BASE-20 | pass | `is_passing` still has two callers; nothing is left without a reader |
| BASE-21 | pass | logs read (result and failure lines) hold test names and fixture text only |
| BASE-22 | n-a | no key, variable or route added |
| BASE-23 | pass | time-out on a live link, drop, refused or unanswered resend, second drop, reload, reconnect each have a test |
| BASE-25 | n-o | fmt.log `FMT-OK` and clippy.log "Finished"; remote_guard was still running when read (guard.log without a result line): the leader needs its result |
| BASE-32 | pass | D-FIX5-9 now holds in every order traced; 10: this round drops no save it kept before (an opening whose resend is refused for good still drops the entry after its read, as in round 1; that text was discarded by the user and is in recovery); 11, 16, 17: F2, F3, the discard and `refill_ssh` are untouched |
| BASE-35 (USER-13) | pass | code decides from the file's bytes; the user is asked only about foreign bytes or a text that is not known to be saved |
| BASE-35 (USER-21) | pass | neutral names only, checked by reading |
| BASE-42 | n-o | no parallelism changed, waits bounded by 30 s; the 2 s base needs the loaded repeats: F12 |
| BASE-46 | pass | fs.rs, place_jobs.rs and supervisor.rs at 47f57419 are byte-equal to the copies of what green-ide.log ran (`cmp`) |
| BASE-47 | pass | `## Readers`, second table; the readers of `is_modified` and `SavesResent` compared with my own search |
| BASE-51 | n-o | the three r2/*.copy files are still there, equal to the source; the closing agent removes them |
| BASE-56 | pass | one helper function, one `Option`; no setting |

APPROVED

## Re-check quick pass 1

**Verdict: APPROVED**. Diff: HEAD 2d6bde9b, one line in `lost_save_tests.rs` (`timed_out` base deadline 2 s to 5 s). No new finding. Nothing was built or run.

### F12: fixed
- The requests of the fixture's window that must succeed now have 6 s (5 s + 1 s per started MiB) instead of 3 s.
- The expiry is still reached: the save under `cut_answers()` times out after 6 s, inside the 30 s of `quiet` (`PATIENCE`). The fixture has no shorter settle or tick limit.
- The link is still up at `heal()`: `stall_after` is 15 s from the last frame and pings go every 5 s, so the margin is about 4 to 9 s (before: about 7 to 12 s). `timed_out` asserts `connected`, so a stall would fail loudly. A base much above 5 s would use up this margin.
- Developer's logs: 3 fixture tests passed 10 times under load in 18 to 19 s, which matches one 6 s wait per window; the loaded set 293 passed 10 times.
- No assertion is changed or weaker.

### Files read
| File | Read |
|---|---|
| crates/vr-ide/src/lost_save_tests.rs | read (whole file and diff) |

Followed in parts: media_reconnect_tests.rs, media_tests.rs (`quiet`), vr-remote testkit.rs, fs.rs (deadline), session.rs (heartbeat limits); logs in qa-artifacts/FIX5-save/r2/.

## Rule check TFIX5-SAVE quick pass 1
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | one line, answers F12 |
| BASE-6 | pass | no comment added or changed |
| BASE-42 | n-o | no parallelism, retry or resource change; the 6 s is the product deadline the test needs to expire, waits are bounded by 30 s, loaded repeats passed; the CI run of this change has not happened (leader pushes) |
