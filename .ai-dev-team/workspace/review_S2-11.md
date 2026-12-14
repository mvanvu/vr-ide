# Review S2-11 — Lifecycle (code + security)

Diff: `git -C .worktrees/s2-11 diff d9437561 1ccc2172` (parts 1–3).

## Findings

[major] crates/vr-ide/src/ssh_conn/registry.rs:196-214 — SEC-S2-14 fail: the socket folder stays after Disconnect/Remove when no master is listed
Scenario: connection up → the master dies on a drop → `Restarter::restart` (connector.rs:124) `retain`s it out of `Masters`. Each restart master that does not come up is `Master::stop`ped, which keeps the folder, and is never pushed. The cycle then ends in GaveUp or a Login stop with `Masters` empty. The user presses Disconnect, Remove or Retry-after-login (retire_owned), or quits. `LiveConn::end` → `end_masters` iterates an empty list, so nothing calls `remove_socket_dir`. A saved-connection place has `link: None`, so `close_now` is not called either. `<state>/cm/<pid>-xxxxxx` stays for the rest of the process, and `sweep_stale` keeps it because the pid is alive. SEC-S2-14 says "Disconnect always sends `-O exit` and removes the dir". This path is common: any drop where the host is still unreachable for 3 tries. No test covers it, because the fakes record `end()` only per listed master.
Fix: in `LiveConn::end` (and `end_on_worker`), after the masters end, always close the connection's own control folder. Use `link.cm.close(&link.ep)`: it is pub, `-O exit` to a missing socket returns at once, and `remove_dir` is a no-op when the folder is already gone. Alternatively, expose a pub `ControlMaster::remove_owned_dir`. Add a lifecycle test: up → master exits → restart fails → GaveUp → disconnect → the cm folder is gone and the lock is free.

[minor] crates/vr-ide/src/remote/mod.rs:475 — the lock can go before an in-flight restart master ends
Scenario: Disconnect while a restart's master is still in `wait_up`. `bounded(sup.stop())` returns after `CLOSE_WAIT` (2 s), but the supervisor thread still runs `start_master`'s failure `Master::stop`, which takes 2 s or more (`-O exit`, then a 2 s wait, then TERM). `owned.end()` then drops the lock, and removes the folder, while that master is still alive. The window lasts milliseconds to about 4 s, and PDEATHSIG still covers a quit.
Fix: for a saved connection's `Ending`, join `sup.stop()` without the bound before `owned.end()`. Each restart step is already cancellable, so the join is bounded by the master's own end ladder.

[minor] USER-22 leftovers ("nothing left")
- crates/vr-ide/src/commands/explorer.rs:1149 and crates/vr-ide/src/places.rs:36 still say "or needs a new login" / "Closed, or needs a new login" for `link_given_up`.
- crates/vr-ide/src/remote_lifecycle_tests.rs:5 (edited by this task): the module header still lists "a link that needs a new login leaving the place offline without a tab", which describes the test that was removed.
- `.ai-dev-team/capabilities.md:205` still lists `ControlMaster::login_argv`.
- crates/vr-ide/src/remote/connect.rs:363: `E::AuthNeeded | E::MasterGone` still show `rlife.st_login_short` ("SSH: login needed"), although MasterGone is now a passing failure that a reconnect fixes on its own.
Fix: reword the three comments, drop `login_argv` from capabilities.md, and either map AuthNeeded/MasterGone to a neutral key or state why "login needed" stays.

## Deviations judged
- Remove writes the store first (entry removal and pending id in one write), then ends the connection, then deletes the secrets on a worker. Accepted against SEC-S2-10/21/22: a refused write changes nothing; a crash or delete failure leaves the id on `pending_delete`, which is retried at start (the "remove anyway" branch); a secret still on its way in stays pending; a restart that reads the keyring after the delete gets Absent → NeedsInput, never a new store. The end order of the connection itself is unchanged.
- Store write on the UI thread: bounded by `LOCK_WAIT` 2 s plus one small write. Accepted.
- `ssh_conn/mod.rs` tick line; `attempt_tests.rs` `live.end()` ×2; i18n `st_login`/`login_needed` removed (no users left): accepted.
- AuthNeeded/MasterGone → Retry: bounded by 3 tries; BatchMode channels never get a secret. Accepted.
- Retry after a login stop with the kept lock: every early return after `kept.take()` puts the lock back; the retired LiveConn ends after its masters. Accepted.

## Files read
.ai-dev-team/workspace/qa-artifacts/_briefs/{S2-11-verify,common,S2-11}.txt; 04_dev_S2-11.md; 02_tasks-ssh2.md row S2-11; 02_plan-ssh2.md "Registry / attempt", "vr-remote master", "Integration points"; 02_threat-model-ssh2.md SEC-S2-10, 14, 15, 16, 19, 20, 21, 22, 30; 02_threat-model-remote.md SEC-R1; 01_spec-ssh2.md AC-9 to AC-11; decisions.md D-SSH2-16, 17, 18, 21, 38, 41, 42; capabilities.md (grep). Whole diff of vr-remote src/{supervisor,remote,error}.rs, ssh/{argv,control}.rs; vr-ide ssh_conn/{connector,lifecycle,registry,mod}.rs, remote/{mod,lifecycle,forget,connect}.rs, i18n en/vi; test diffs: attempt_tests, remote_lifecycle_tests, e2e_sshd, lifecycle_tests (end order, remove, first pass). Callees: master.rs spawn_master/end/stop/Drop, control.rs plan/window_name/close/remove_socket_dir, askpass.rs start/Drop, store.rs remove, supervisor.rs stop/master_ready, remote/mod.rs bounded*, forget.rs cleanup, explorer.rs:1149, places.rs:36.

## Rule check S2-11
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-10 | pass | Store::remove(id, pending) first; delete worker for both kinds; pending kept on failure (lifecycle_tests a_secret_that_could_not_be_deleted…); first pass retries pending |
| SEC-S2-14 | fail | folder not removed when `Masters` is empty (finding 1); sweep_stale keeps own and live pids (test) |
| SEC-S2-15 | pass | fresh `questions()` + token per restart; `spawned` registers the pid before `wait_up` (supervisor.rs start_master; tests each_restart… and reconnect_through_ssh_gives_each…) |
| SEC-S2-19 | pass | Grants::new(auth, false) per restart (≤1 grant); host key → HostKeyUnknown stop; Login → Next::Fail; automation_stopped set in follow_links; MAX_TRIES 3 |
| SEC-S2-21 | pass | end_place: editor-strip + panel tabs → supervisor → helper → uninstall over owned link → masters newest first → lock (test + red proofs) |
| SEC-S2-22 | pass | shutdown → disconnect_all first; restart masters spawned on the spawner (PDEATHSIG); start-up sweep. Minor race in finding 2 |
| SEC-S2-30 | pass | live_count covers attempts, live views and tests; 17th → TooManyConnections |
| SEC-R1 | pass | forget::helper_plan takes `LiveConn.install_dir` from the connection's own connect options; test changes the setting after connect |
| AC-9 | pass (code) | tab close does not touch masters; disconnect order as SEC-S2-21 |
| AC-10 | pass (code) | state_of: Reconnecting{n≤3}/Stalled → Busy(Reconnecting); GaveUp → Offline (Retry) |
| AC-11 | pass (code, Remove part) | entry, both secrets, held secret (view; the Restarter copy goes with the supervisor), helper with its own folder, recovery copies |
| USER-22 | fail | leftovers listed in finding 3 |

CHANGES_REQUESTED

## Re-check fix round 1 (8d3b585f)

Earlier findings:
1. [major] socket folder with an empty `Masters`: **fixed**. `LiveConn::end` and `end_on_worker` call `remove_own_folder` → `ControlMaster::close_left` after the masters and before `drop(lock)` (registry.rs:205, 1510). `close_left` sends `-O exit` only when something is still at vr-ide's own socket path; otherwise it removes the folder with no ssh, and does nothing with the user's ControlPath. The folder is per connection (`plan_owned` → fresh `<pid>-xxxxxx`), so no other connection's folder is touched. Every end path reaches it: Disconnect, Remove, retire_owned, disconnect_all, not-kept. Tests: `a_connection_whose_masters_are_all_gone_still_removes_its_socket_folder` (Login stop; GaveUp ends through the same `LiveConn::end`), the folder assert in the end-order test, and vr-remote `master_close_left_…`. Red proof A in the notes.
2. [minor] lock before the in-flight restart master: **fixed**. remote/mod.rs:481 `Some(sup) if owned.is_some() => sup.stop()`. Restarter's failure `Master::stop` now finishes before `owned.end()`. Test `a_disconnect_during_a_restart_keeps_the_lock_and_folder_until_that_master_ended` asserts `locked=true:folder=true` when the restart master ends after CLOSE_WAIT. Red proof B.
3. [minor] USER-22: **fixed**. A grep for `login_argv|needs a new login|LoginNeeded|argv::login|waiting for a login` over crates/ finds nothing. capabilities.md drops `login_argv` and lists `plan_owned` and `close_left`. `rconnect.err_master_gone` is in the `[rconnect]` section of both en.toml:782 and vi.toml:777. `rlife.st_login_short` stays only for a real `FailReason::Login` (remote/lifecycle.rs:208). The test covers en and vi.

Judgement of the unbounded supervisor join (item 2 of the brief):
- No hang reaches the UI. Disconnect, Remove and Retry run the join on the end worker. At quit, `shutdown` waits for each closing worker at most CLOSE_WAIT×4 = 8 s (`wait_closing`), the same limit as before.
- Backoff (1+4+16 s): `Stop::wait` is a condvar and returns as soon as `stop.set()` runs, so it adds no wait. These steps after Stop cannot be cancelled: `master_alive` → `cm.check`, up to CONTROL_TIMEOUT 10 s with a fresh AtomicBool (a local socket, so slow only for a hung master); after a cancelled `wait_up`, `stderr_tail` (≤2 s) plus the `Master::stop` ladder (≤8 s); a restart master that came up during the stop goes through `m.end`; in `adopt`, one `OpenRoot` (CALL_DEADLINE 10 s), then `rearm_watches` and `resend_lost_saves`, which have no `ended()` check (one write deadline per lost save).
- Worst wait a user sees: after Disconnect, Connect on the same row shows "connecting in another window" until the end worker drops the lock. This is normally under about 2 s and about 10 s at most for one blocking step. It is longer only when the link stalls again while lost saves are being resent. The end order (supervisor → helper → masters newest first → folder → lock) holds, and AC-9/10/11 are not broken.

New findings:

[minor] crates/vr-ide/src/remote/mod.rs:481 — at quit, a stuck supervisor now skips the ordered end instead of delaying it by 2 s
Scenario: the user quits while a saved connection's supervisor is in a step longer than 8 s (for example the `Master::stop` ladder of a restart master that ignores `-O exit` and TERM, or `OpenRoot` or a lost-save resend over a link that stalled again). `wait_closing` gives up on that worker after 8 s, and the process exits before `remote.shutdown` and `owned.end` run. The masters then die by PDEATHSIG, the helper on hang-up, the lock when the fd closes, and the folder in the next start's sweep. These are the SEC-S2-22 fallbacks, not the SEC-S2-21 order. Before this round the worker stopped waiting after CLOSE_WAIT and still ran the rest in order. The case is rare, and every resource still goes.
Fix: bound the join once the window closes, as `bounded_helper_end` does: `Some(sup) if owned.is_some() && !window_closing.load(Acquire) => sup.stop()`, otherwise `bounded(..)`. Disconnect keeps the full join, and quit keeps the order.

[minor] crates/vr-ide/src/ssh_conn/registry.rs:1101 — Connect right after Disconnect names another window (existed before this round; the round makes the window longer)
Scenario: Disconnect, then Connect on the same row while the end worker still holds `IdLock`. `lock_id` returns `Ok(None)`, so the row shows `Fail::OtherWindow` ("connecting in another window"), which is wrong. Before this round the window was the masters' end ladder. Now a blocking supervisor step adds up to about 10 s. A later Connect works.
Fix: keep a per-id "closing" mark while the end worker runs and show it as Busy (or queue the Connect) instead of OtherWindow. Or have `connect_with` wait briefly on the lock when this window has a closing worker for that id.

## Files read (re-check)
qa-artifacts/_briefs/{S2-11-recheck1,common}.txt; review_S2-11.md; 04_dev_S2-11.md "Fix round 1", "New states (round 1)"; round diff 1ccc2172..8d3b585f (all 12 files); callees: control.rs close/send_exit/remove_socket_dir, supervisor.rs Stop/Clock/start_master/stop/run/cycle/master_ready/adopt, connector.rs Restarter::restart/answer_on_thread, master.rs stop/END_STEP, remote/mod.rs bounded/end_later/end_place_then/end_owned_later/retire_link/wait_closing/shutdown, registry.rs connect_with (lock path), lifecycle.rs disconnect/end_conn/remove/follow_links, fs.rs RemoteFs::new/resend_lost_saves, watch.rs rearm; 01_spec-ssh2.md AC-9..11; 02_threat-model-ssh2.md SEC-S2-14/15/21/22; capabilities.md:205,306.

## Rule check S2-11
| Rule | Result | Evidence |
|---|---|---|
| AC-9 | pass (code) | the end order is unchanged and the folder now goes before the lock; tab close is untouched |
| AC-10 | pass (code) | the round leaves the state mapping as is; Stop on the backoff wait is immediate |
| AC-11 | pass (code) | Remove → end_place_then with owned → full supervisor join → helper → uninstall → masters → folder → lock; secret deletion is unchanged |
| SEC-S2-14 | pass | `close_left` after the masters on every end path; test with an empty list + red proof A; vr-remote test: `-O exit` only to a socket that is left |
| SEC-S2-15 | pass | the askpass thread of a restart stops on `done` before `start_master` returns; with the full join it ends before the folder is removed |
| SEC-S2-21 | pass | supervisor (full) → helper → masters newest first → folder → lock; test `…keeps_the_lock_and_folder_until_that_master_ended`; at quit see minor finding 1 |
| SEC-S2-22 | pass | quit stays bounded at 8 s per worker; an abandoned worker falls back to PDEATHSIG, fd close and the start sweep |
| BASE-3 | pass | red proofs A and B in the notes, each red on its named assertion; files restored identical |
| USER-22 | pass | the grep over crates/ is clean; the new key exists in en and vi |

APPROVED

## Re-check fix round 2 (df7d1efb)

Earlier findings:
1. [minor] stuck supervisor at quit: **fixed**. remote/mod.rs `end_later` now runs a saved connection's `sup.stop()` through `bounded_unless_closing(&window_closing, None, ..)`. While the window is open, the limit is `None`, so the wait polls every 50 ms with no bound and the lock and folder outlive the restart master (the round-1 guarantee; the existing test `a_disconnect_during_a_restart_keeps_the_lock_and_folder_until_that_master_ended` still covers it). Once `shutdown` sets `window_closing` (Release/Acquire), the next poll gives a limit of CLOSE_WAIT counted from when the wait started. A Disconnect end that has already waited longer than that returns within 50 ms. Then the helper, the link, the masters newest first, the folder and the lock follow in order. The 50 ms poll is sound: `recv_timeout(min(left, 50 ms))` returns on Disconnected as well as on Ok, and a zero `wait` returns before calling `recv_timeout(0)`. A restart master the supervisor is still stopping is not in `Masters` and dies with the process, as accepted in SEC-S2-22. Tests `at_quit_a_stuck_supervisor_does_not_hold_back_the_ordered_end` and `a_quit_during_a_disconnect_bounds_the_supervisor_wait_it_started_without_one` assert `end:100:…locked=true`, that the folder is gone, that the lock is free, that the end did not wait for the restart, and that it took less than END_ALL_WAIT. Red proofs R1 and R1b in the notes.
2. [minor] OtherWindow for this window's own end: **fixed** by queueing. Races checked:
   - Double start: `connect_with` returns early when `queued.is_some()`, and `start_queued` takes the queued connect before it calls `connect_with`, so each tick starts at most one. The test asserts a single new pid.
   - A queued connect that outlives its row: Stop (`registry::stop` takes it), Disconnect and `disconnect_all` (`end_conn` → stop, before any tick of the quit loop), Remove (the view has no attempt, so the `retain` drops it with `gone`), and `set_entries` for an entry that left the store (the view is not kept, since it has no attempt and no live). None of them leaves it running.
   - Another window takes the lock in the meantime: `start_queued` hands the connect to `connect_with`, where `lock_id` → `Ok(None)` and `holds_lock` is false, so the row shows OtherWindow. That is true at that point.
   - Telling this window's lock from another's: the `Arc<()>` is a field of `IdLock`, so it drops after `Drop::drop` unlocks, and `held_mark` hands out only `Weak`s, so no strong clone can keep it alive. Both places that take a lock (connect, test) record it, and the retry path reuses a lock that was already recorded.
   - 17th connection: `live >= MAX_SESSIONS` is checked before the connect is queued and again when it starts. A connect that is rejected at start shows Idle with the TooManyConnections notice.
   - A form Test running for that id: the `testing` check comes before the lock, so the row still shows "testing". A Test that takes the freed lock before the tick keeps the connect queued until the Test's lock goes, then the connect starts.
   - Display: master's `explorer_ssh::plan` maps `Busy(_)` to the first action Stop, and Stop now clears a queued connect.
   - Form Test: `in_use || holds_lock` → `ssh_attempt.in_use`.
   Tests and red proofs R2 to R5 are in the notes.
3. Nothing new is broken. There is no `.watch(` and no `bounded_helper_end` left in the 3 files, and capabilities.md:326 documents the new API. No stub or old name is left (USER-22).

New finding:

[minor] crates/vr-ide/src/ssh_conn/registry.rs:1298 — the form Test's text for "still ending" does not match the row
Scenario: Disconnect, then Test in the Edit form while the end worker still holds the lock. The row shows Idle, but the detail says `ssh_attempt.in_use` "this connection is connecting or connected in this window; test it once it is disconnected". The user has already disconnected. It is transient (about 2 s normally, about 10 s at most) and only the wording is wrong.
Fix: either accept it (the developer reused the existing text to avoid new keys), or add an en and vi key such as "this connection is still disconnecting in this window; test it again in a moment".

## Files read (re-check 2)
qa-artifacts/_briefs/{S2-11-recheck2,common}.txt; review_S2-11.md "Re-check fix round 1"; 04_dev_S2-11.md "Fix round 2"; round diff 8d3b585f..df7d1efb (all 5 files); callees and callers: registry.rs connect_with/retry/set_entries/live_count/in_use/has_attempt; lifecycle.rs end_conn/remove/disconnect_all/tick; remote/mod.rs shutdown and constants; master explorer_ssh.rs plan/has_status; en/vi_attempt.toml in_use; capabilities.md:326.

## Rule check S2-11
| Rule | Result | Evidence |
|---|---|---|
| AC-9 | pass (code) | end order unchanged; at quit it now runs within the close bound (test asserts took < END_ALL_WAIT) |
| AC-10 | pass (code) | a queued connect reuses Busy(Connecting) and Stop; a connect started later maps states as before; OtherWindow only when it is true |
| AC-11 | pass (code) | Remove drops a queued view; the end of a removed connection still waits for its supervisor in full while the window is open |
| SEC-S2-14 | pass | `close_left` before `drop(lock)` unchanged; folder-gone assert in both quit tests |
| SEC-S2-21 | pass | window open: supervisor → helper → masters → folder → lock (round-1 test still passes); at quit the same order with the supervisor bounded by CLOSE_WAIT |
| SEC-S2-22 | pass | quit bounded; a restart master not yet adopted dies by PDEATHSIG on exit; an abandoned supervisor thread holds no lock |
| BASE-3 | pass | red proofs R1, R1b, R2–R5 each fail on their named assertion; restored files are identical (fix2-red.log) |

APPROVED
