# Review P2-19 (QC D3)

Verdict: APPROVE (no blocking findings; two low notes).

## Checks
- Root cause: correct. from_session opened the view while a Restore check was pending; the later tab insert in reopen_saved (restore.rs, active += 1) staled the picker anchor and board_tab::sync closed the view. Parking until waiting()==0 fixes it.
- Held forever: no. view_after_wait runs after every reopened() call (success, refused Err, busy-kept to restore_kept, worker Disconnected -> Err via team_start.rs finish). The busy retry re-pushes a Restore check, so waiting>0 and it waits for the retry, whose end falls into one of the above. A check that fails to start at retry (restore.rs:350) returns, then view_after_wait releases. A synchronous failure in the initial team_start::check (restore.rs:211) happens before from_session reads waiting(), so no park. There is no tab to close while waiting (the tab does not exist yet). Window quit drops everything; capture_view still saves the held view. OK.
- No double open: take_restored_view is once; restore_view is Option::take()n; opens only when the last waiting job ends. OK.
- No-team case: waiting()==0 so the view opens immediately as before; covered by test 2.
- Tests: test 1 asserts capture_view == held view right after launch (deterministic, no pass run yet) and the Agent pane after settle; it fails without the fix (the view is dropped, picker left). Test 2 is a regression guard for the no-team path (passes before and after, as intended).

## Findings
- LOW, restore.rs:333 (view_after_wait) / restore.rs:99: a late restore overrides the user's picks. If during the wait the user opens a view themselves (Board, another task's Agent) or picks a tab, restore_view -> board_tab::show then sets the agent pane to the saved task, replacing their choice; and capture_view (restore.rs:75) returns the held view over what the user now shows if they save in between. The wait is normally short (a copy check), longer only with the busy retry, so impact is small. Suggest: drop restore_view if the user opens any team view/tab during the wait (or have capture_view prefer a live shown board).
- LOW, session_view_tests.rs: no test for the kept/refused path (busy twice -> restore_kept, or a failing check) showing the view still opens and is not held; the code handles it by inspection.

No other issues. Read-only review; cargo not run.
