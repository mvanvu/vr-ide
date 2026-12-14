# Review P5-A (code + security), commit 4ce627a1 (base fda9864e)

Reviewed the committed tree (`git show 4ce627a1:<path>`). The worktree currently has an uncommitted qc probe in
registry.rs:1652 (`Some(p) if false =>`). I did not review it and it must not be staged. The committed sources are
byte-identical to `qa-artifacts/P5-A/copies/` (cmp), so green.log/test2.log ran this code.

## Earlier findings
- C1 (Edit during an attempt dropped): **closed**. set_entries updates a busy view (registry.rs:426-438). The attempt
  keeps `Attempt.entry` for its target, registration, failure text (finish_conn:1043) and the Up it becomes (pump:556).
  Retry and connect_with read `view.entry`. Test an_edit_saved_while_connecting_is_used_by_the_next_retry. The new
  window this opens is N1.
- C2 (retry with edited target → HelperFailed + orphan place): **closed**. place() refills only on the same target. On
  another target it calls leave_old_place, which keeps the text (keep_discarded + quit.kept) and then closes the place,
  or unties it (`conn = None`) and shows the error. One place per id. Unsaved text: kept, or the place stays with its
  docs. recovery_dir is None only in tests, as with S8 Discard.
- C3-part: **closed**. retry rebuilds on Failed when `!same_link(live.entry, view.entry)` or on
  Login/Version/Protocol. An unedited GaveUp still takes retry_place. Test covers all 3 rows.
- S1: **closed**. grant_current returns `Newer` only when the stored digest equals binding(saved entry with the same
  id). Both callers refuse with NeedsInput and never give that secret. A digest that matches neither entry, or an
  unreadable store, still deletes (grant_unless). So `Newer` cannot be used to keep or use a secret for a different
  entry.
- S2: **closed**. SharedHeld is cleared by drop_held (set_entries on a stale binding, follow_links on
  Login(AuthFailed)). give_secret reads the cell at each prompt. Two tests.
- S3: **closed**. on_up returns on `dismissed`, stop clears `typed`, and remove keeps pending_delete when `attempt`.
  Test is deterministic: Up waits for a pump the test controls.
- M4: **closed**. kept_place is used by place_of (Connect, Disconnect, S7 facts, S7 Save All, remove listing),
  end_conn and remove. take_refill is called before the place closes.

## New findings
[major] registry.rs:919-957 + actions.rs:585-596 (also :566-583) — CWE-451: the S9 / S5 dialog names the edited host
while the running attempt sends to the old one.
Data path: Edit saved while Busy::Keyring (unlock prompt up to UNLOCK_TIMEOUT 30 s; Edit is always enabled on the
menu, explorer_menu.rs:382) → set_entries puts the new host in `view.entry` → keyring answers Locked/None →
on_keyring pushes AskSecret (no binding re-check, unlike on_secret_question:843) → actions `entry_of` returns
`v.entry` → `ask_secret` shows `user@moved.example` → answer_secret gives the typed password to the master of
`Attempt.entry` (box.example).
Exploit/impact: in the C1 scenario (the user fixes a host typo while connecting), the password for the real server is
sent to the typo host. The host-key dialog has the same mismatch: it shows the new host/port next to the old host's
fingerprint. Before P5-A, `view.entry` was frozen during an attempt, so the dialog named the host being contacted.
on_up's binding check only stops the keyring write, not the send.
Fix: (1) in on_keyring, before asking (and in answer_secret before giving), refuse with NeedsInput when
`binding(ctx.entry,kind) != binding(ctx.current,kind)`, the same rule as on_secret_question. (2) Render S9/S5 from the
attempt's entry: carry `Arc<SavedConnection>` (or its target) in AskSecret/AskHostKey, or add a
`registry::attempt_entry(app,id,n)` that entry_of prefers. Test: hold a locked keyring, set_entries(moved), release →
no AskSecret (or the dialog target is box.example).

[minor] lifecycle.rs:166-176 — D-SSH2-5 on Remove: forget::cleanup → end_place → take_owned takes `v.live` before
`v.drop_held()` runs. So the shared cell held by the owned LiveConn and by the Restarter is not cleared, and a restart
already running can still send the held secret (to the host it is bound to) until the supervisor ends. The same was
true before P5-A. Fix: call `v.drop_held()` before cleanup/take_owned.

[minor] registry.rs:1704-1712 — BASE-16: leave_old_place repeats actions::leave's Discard arm (keep_discarded +
quit.kept notice). Fix: one shared `keep_and_tell(app,&docs) -> Result<(),String>`.

## Rule check P5-A
| Rule | Status | Evidence |
|---|---|---|
| AC-9 | pass | end_conn/kept_place closes the kept place; test a_place_left_by_a_failed_login_stop_retry_is_closed_by_disconnect_and_remove |
| AC-10 | pass | unedited GaveUp still uses retry_place (row 3 of a_retry_of_a_kept_place_…) |
| AC-11 | pass | set_entries drops held + live cell on a binding change; existing Edit-delete path untouched |
| Edge "edit while connected → next connect" | pass | LiveConn.entry/Attempt.entry vs view.entry; retry rebuild; C1/C2/C3 tests |
| SEC-S2-9 | fail | grant_current/Newer are correct, but N1 sends a secret typed for the shown (new) entry to the old entry's host |
| SEC-S2-10 | pass | on_up dismissed, stop clears typed, pending kept when attempt (remove:197); test a_remove_during_the_login_… |
| D-SSH2-5 | pass | drop on reconnect AuthFailed, binding Edit and Remove (view copy); live-cell order on Remove is minor 2 |
| D-SSH2-87 | pass | leave_old_place: keep → close, else untie + error; no S8 question; no text lost |
| BASE-3 | pass | red.log 0/9, green.log 9/9; "timed out waiting" is the cap of `w.until` event conditions; the only loop polls a log line with a 5 s cap; NoWait clock |
| BASE-16 | pass (minor) | login-stop rebuild path, disconnect_place_then, keep_discarded, place_docs reused; minor 3 |
| BASE-51 | pass | copies restored, cmp identical to the commit |
| USER-13 | pass | rebuild vs retry, old place, Newer refusal all decided in code |
| USER-21 | pass | added lines: only box.example, moved.example |

## Files read
04_dev_P5-A.md; 06_final_review_ssh2_{correctness,security}.json; verify-C{1,2,3}/verdict.md; decisions.md
(D-SSH2-5/56/59/85/87/88); 01_spec-ssh2.md l.40-70; 02_threat-model-ssh2.md l.165-180; red.log, green.log; diff
fda9864e..4ce627a1 (7 files); registry.rs (pump, on_up, pump_storing, on_question, on_secret_question, ask_keyring,
on_keyring, finish_conn, retry, kept_place, stop, answer_secret, place, leave_old_place); lifecycle.rs (take_owned,
end_conn, remove, disconnect_all, follow_links); actions.rs (run, entry_of, AskSecret/AskHostKey handlers, disconnect,
leave, ask_remove, remove); app.rs keep_discarded; remote/lifecycle.rs end_place; remote/mod.rs shutdown;
ssh_dialogs.rs ask_secret/ask_host_key; secret_store.rs binding, unlock timeout; model.rs SavedConnection.

CHANGES_REQUESTED P5-A

## Round 1 re-check (9d595189)

Reviewed the committed tree (`git show 9d595189:<path>`), round diff 4ce627a1..9d595189 (7 files), and the round's
effect on the task diff fda9864e..9d595189. Evidence logs r1-red/redA/redB/ssh/rel/green/guard read.

### Earlier findings
- [major, CWE-451] S9/S4 dialog names the edited host: **closed**.
  - registry.rs:868-870 `edited_since(ctx, kind)` compares binding(Attempt.entry) with binding(view.entry). It is used by
    on_secret_question (:843) before `given`, held or keyring, and by on_keyring (:929) before any give or AskSecret.
    A keyring `Ok(Some)` is refused too, which errs on the safe side. Ctx.entry = `a.entry` and Ctx.current = view.entry
    (pump :528-531). Tests use `current: &run.entry`, so tests are never refused.
  - answer_secret (:1528-1545) reads view.entry at answer time and refuses a typed secret on a binding change
    (NeedsInput, `typed` not set, nothing stored).
  - actions.rs:363 `asked_entry` = `registry::attempt_entry` (:1568), else entry_of. Both AskHostKey (:581) and
    AskSecret (:597) use it. AskHostKey (:801) and AskSecret (:957) are the only places that push a dialog event; restarts
    raise none. The S4 dialog text and the `SshAsk::HostKey.name` used by the hk_cancelled/hk_timeout notices now come
    from the attempt's entry.
  - Race probe, Edit A→B→A while S9 is open: at answer time the bindings are equal, so the secret goes to A, which is
    the host the dialog named and the one on_up binds the stored copy to. Edit A→B: refused. In every order the
    secret goes only to the host the dialog named and the saved entry is bound to. An Edit landing between the
    AskSecret push and the dialog opening: the dialog names A, and the answer is refused. Host-key accept after an
    Edit confirms A's key, which is A's dialog, and the next secret prompt is then refused by edited_since. No
    fail-open path found.
- [minor] Remove clears the held secret after take_owned: **closed**. lifecycle.rs:156-157 `v.drop_held()` runs before
  take_refill, kept_place use and cleanup. The later call was removed (:174-176), and nothing re-fills held in between,
  because on_up returns on `dismissed`. Test remove_drops_the_held_secret_the_restarts_read was red (r1-red.log
  lifecycle_tests.rs:1858) and is now green.
- [minor, BASE-16] keep-and-notice repeated: **closed**. actions.rs:757 `keep_and_tell` is used by `leave` Discard
  (:747) and by registry `leave_old_place` (:1738). The behaviour is the same: notice only when files were kept, error
  passed up.
- qc low (on_up `dismissed` guard): **closed**. The new test was red with the guard removed (r1-redB.log
  `left: Busy(StartingHelper)`).
- The round reopened nothing closed in round 0. on_secret_question is the same logic, now behind a helper. set_entries,
  retry, place/leave_old_place routing, kept_place and grant_current are unchanged in this round.

### Probes
- `hold_gets` test helper: `MemoryStore`, its `gets` field and its `SecretStore` impl are all `#[cfg(test)]`
  (secret_store.rs:1011-1129), so none of it is in a build. `get` records the call before it waits, so the test waits
  on a recorded Get rather than on a timer.
- Note (pre-existing, not filed): the S5 Details of a Failed row (actions.rs:779 `details` → entry_of) names the saved
  entry. After an Edit it can show the new host, and `keygen_command`, next to the old attempt's failure. This was
  reachable before P5-A (an Edit after a failure updated a Failed view at fda9864e:407-413). No secret is involved.
  Candidate follow-up: keep the failed attempt's host with `ConnState::Failed`.

### New findings
None.

## Rule check P5-A r1
| Rule | Status | Evidence |
|---|---|---|
| AC-9 | pass | Remove order change only (drop_held first); kept_place/end_conn unchanged; r1-ssh 350/0 |
| AC-10 | pass | retry/retry_place untouched this round |
| AC-11 | pass | set_entries drop on stale binding unchanged; answer_secret/on_keyring additionally refuse after a binding Edit |
| SEC-S2-9 | pass | edited_since in on_secret_question:843 + on_keyring:929, answer_secret:1538-1545; dialogs via asked_entry (actions:581,:597); tests an_edit_saved_while_the_keyring_answers_…, a_password_typed_after_an_edit_…, a_host_key_question_names_… red→green |
| SEC-S2-10 | pass | on_up dismissed guard now has its own red→green test (r1-redB); remove keeps pending_delete when attempt (unchanged) |
| BASE-3 | pass | r1-red / r1-redA: 4 failing at the expected asserts; r1-redB: guard mutation fails; r1-green 5/5; item 3 is a refactor covered by existing S8 tests |
| BASE-16 | pass | keep_and_tell shared by leave (Discard) and leave_old_place; edited_since shared by 2 callers |
| BASE-51 | pass | dev notes: copies-r1 restored, cmp same; committed files reviewed via git show |
| USER-13 | pass | refusal on binding change, the dialog's entry and the drop order are all decided in code |
| USER-21 | pass | round-1 added lines: host.example, moved.example, /home/user only |

## Files read (round 1)
04_dev_P5-A.md (## Round 1); review_P5-A.md (round 0); diff 4ce627a1..9d595189 (7 files); registry.rs at 9d595189
(Ctx, set_entries, pump, on_question, on_secret_question, edited_since, ask_keyring, peek, on_keyring, attempt_of,
answer_host_key, answer_secret, attempt_entry); actions.rs (asked_entry, entry_of, route, details, ask_remove, remove,
leave, keep_and_tell); lifecycle.rs remove; secret_store.rs MemoryStore (cfg(test) block);
commands/ssh_dialogs.rs (ask_host_key, ask_secret, answer, timed_out); registry.rs set_entries at fda9864e;
qa-artifacts/P5-A r1-*.log.

APPROVED P5-A (round 1): 0 blocker, 0 major, 0 minor
