# Review LT-CLOSE — round 0 (commit 9c90fd5f on team/lt-close, base 0ac123e6)

## Findings

[minor] crates/vr-ide/src/remote/mod.rs:1302 — doc comment of `shutdown` tells history ("their helpers' ends now bounded by CLOSE_WAIT")
Scenario: "now" describes the change, not the behaviour (BASE-6); a later reader cannot tell what it is "now" compared to.
Fix: "…finish their own ends first, each helper's end then bounded by [`CLOSE_WAIT`] like their other steps."

[minor] crates/vr-ide/src/remote_lifecycle_tests.rs (the_window_close_does_not_wait_for_a_slow_helper_end) — the `quit <= CLOSE_WAIT * 4` assert does not tell the fix from the mutation
Scenario: with the mutation (`window_closing` never read) the worker ends at about 6 s, still under 8 s, so only the `seen == [false]` oracle goes red (red-mut.log confirms this). The time assert only fails when the worker overruns `wait_closing`'s own cap, and then only by microseconds.
Fix: none needed for the verdict. If kept, add a comment saying it guards the window's bound, not the cut-off.

No blocker or major findings.

## Leader's points

- **A reconnect while a place is ending (up to 10 s)**: agree it is safe. The only end that can overlap a new connection of the same place is `retire_link` (refill from `add_place`). The new handover link comes from a fresh `backend.plan` (connect.rs:459), and each plan makes its own random control folder (control.rs:116-156). So the old end's `close_now(old link)` sends `-O exit` only to the old socket. With the user's own ControlPath, `close` does nothing (control.rs:191). The old `remote.shutdown(true)` works only on the old helper's session. The supervisor's in-place reconnect does not go through `end_later`, and `retire_link` stops the old supervisor first. Forget plus a quick new connect to the same target already raced the uninstall before this change. The uninstall's in-use check (scripts.rs UNINSTALL, 3 probes) still covers a running helper. Not widened in a way that loses data: the old code ran the uninstall at 2 s against a still-running helper. Not a finding.
- **`end_places` keeps bounded(CLOSE_WAIT) on quit**: agree. Quitting stays bounded by: `wait_closing(CLOSE_WAIT * 4)` per closed place, unchanged; `window_closing` stored before it, so any helper end still waiting is cut to CLOSE_WAIT from its own start (≤ 50 ms `WINDOW_CHECK` lag), the same bound as the old `bounded`; then `end_places` with `bounded` steps and `close_now`. Nothing new runs on the UI thread. When `-O exit` goes out before a slow helper finished, the helper is already in its cleanup ladder, and SIGKILL comes at 5 s on the server whether or not a client is there. No orphan.

## Changed waits / bounds (oracle check)

- `wait_closed` (test-only barrier): CLOSE_WAIT*4 (8 s) changed to END_WAIT (16 s = HELPER_END_WAIT + 3*CLOSE_WAIT). **Agree.** It is a barrier, not an oracle. Each spy records ordering at the moment of the backend close, whatever the barrier length. The worker's helper step may now legitimately take up to 10 s. A shorter barrier would read the spies before the close happened.
- `end_later` helper step: CLOSE_WAIT (2 s) changed to HELPER_END_WAIT = SHUTDOWN_DEADLINE (10 s), cut to CLOSE_WAIT once the window closes. **Agree.** This fixes the measured cause: the helper's ladder runs up to ~6 s by design (SEC-R20), and the 2 s cut broke the SEC-S4 order. The wait stays on the worker. It reuses the call's own deadline, so no new magic number.
- Window bounds asserted by existing tests (`quit <= CLOSE_WAIT * 5` in a_hung_master_and_supervisor_do_not_hold_the_close; `took < CLOSE_WAIT` in closing_a_place_on_a_hung_link_does_not_hold_the_window): unchanged. No existing test edited.
- Server ladder: the second SIGHUP rides the existing 1 s TERM pass. HUP_WAIT, TERM_WAIT and KILL_WAIT are unchanged, as is the SEC-R20 order (HUP, TERM, 5 s, KILL).

## Files read
- `git show 9c90fd5f` (crates/vr-ide/src/remote/mod.rs, crates/vr-ide/src/remote_lifecycle_tests.rs, crates/vr-server/src/procs.rs)
- crates/vr-ide/src/remote/mod.rs:940-1320 (add_place, bounded, end_later, end_place_then, retire_link, end_places, wait_closing, shutdown)
- crates/vr-ide/src/remote/connect.rs:60-150 (Backend::close/uninstall/connector), :459 (plan per connect)
- crates/vr-remote/src/ssh/control.rs:116-206 (window_name, plan, close)
- crates/vr-remote/src/ssh/scripts.rs:95-125 (UNINSTALL in-use check)
- crates/vr-ide/src/remote/forget.rs:150-215 (answer, Uninstall; no deadline on `done`)
- crates/vr-server/src/procs.rs:230-335 (ladder, pass, wait_gone), :601 (session_child)
- crates/vr-server/src/conn.rs (grep: Shutdown/EOF reach `procs::cleanup`)
- crates/vr-ide/src/event_loop.rs:150-185 (single `remote::shutdown` call)
- crates/vr-ide/src/remote_lifecycle_tests.rs:464-509 (Tied), 1133-1153, 1353-1395
- 02_threat-model-remote.md SEC-R20, SEC-S4 rows; 04_dev_LT-CLOSE.md

## Rule check LT-CLOSE
| Rule | Status | Evidence |
|---|---|---|
| LIFE (every child ended) | pass | Server: a shell that absorbed the first HUP now ends at the 1 s pass by the second HUP. Before, it lasted until SIGKILL at 5 s; red-srv shows status 9 on base, HUP after. The helper is never cut before its ladder ends, except on window close, where the server-side ladder still finishes alone. |
| LIFE (no leak) | pass | `bounded_helper_end`'s thread ends with `remote.shutdown`, which has its own 10 s deadline. `window_closing` is set once; RemoteUi is not reused after `shutdown` (only caller: event_loop.rs:167). The login is dropped on the worker after the close, as before. |
| LIFE (bounded waits) | pass | The helper wait is ≤ SHUTDOWN_DEADLINE on the worker and ≤ CLOSE_WAIT once the window closes. `wait_closing` per place is unchanged at CLOSE_WAIT*4. |
| LIFE (no hang on quit) | pass | No UI-thread wait added. Existing `a_hung_master_and_supervisor_do_not_hold_the_close` bound is unchanged. The new `the_window_close_does_not_wait_for_a_slow_helper_end` is red under the mutation (red-mut.log). |
| COST-31 | pass | Shell not hung up: procs_a_shell_that_let_the_first_hang_up_pass…, red on base (red-srv). Helper not ended before the link close: close_waits_for_a_helper_whose_program_ignores_the_hang_up, red on base (red-ide `[(true,false)]`). Quit blocked: guard test red under the mutation, plus the existing hung tests. Reconnect racing an end: no defect, verified above (fresh control socket per connect). The notes keep it under Self-review rather than as an n-a line under Failure cases; documentation only. |
| BASE-11 | pass | Worktree clean at 9c90fd5f. Instrumentation was undone by `cp` from orig/ copies with `cmp` (BASE-51), with no git restore or guard bypass. |
| BASE-32 | pass | SEC-R20 order and timing kept (HUP, TERM, 5 s, KILL). The SEC-S4 order (helper ended, then link closed, then login hung up) is now kept also for a slow helper. D-NOAI-12 untouched. |
| No loosened oracle | pass | The only changed waits are listed above, each with "agree" and a reason. No assert bound changed; new oracles are event/exit-status based. |

APPROVED
