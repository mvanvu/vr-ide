# LT-CLOSE remote close / forget red under load: measure first, fix the real cause
- Worktree: .worktrees/lt-close (branch team/lt-close, base 0ac123e6)
- Files changed: crates/vr-server/src/procs.rs (ladder: SIGHUP again with the SIGTERM pass; doc of TERM_WAIT; 1 test), crates/vr-ide/src/remote/mod.rs (end_later waits for the helper's Shutdown up to HELPER_END_WAIT = SHUTDOWN_DEADLINE, cut to CLOSE_WAIT once the window closes; `window_closing` flag set by `shutdown`; `wait_closing(app, each)`; test-only END_WAIT for `wait_closed`), crates/vr-ide/src/remote_lifecycle_tests.rs (2 tests + helper). dist/server rebuilt in the worktree (scripts/build-server.sh, untracked).
- Tests added: procs::tests::procs_a_shell_that_let_the_first_hang_up_pass_is_hung_up_again_before_sigkill; remote_lifecycle_tests::close_waits_for_a_helper_whose_program_ignores_the_hang_up; remote_lifecycle_tests::the_window_close_does_not_wait_for_a_slow_helper_end (+ helper hold_the_ssh_tab).
- Commands run + result (trimmed output): see ## Evidence.
- Deviations from the plan (with reason): the window's close wait per closed place stays CLOSE_WAIT * 4; a place end's helper wait is now up to 10 s on its worker (never the UI thread) unless the window closes, which cuts it back to CLOSE_WAIT. No oracle changed; no existing test edited.
- Out-of-scope issues noticed: (1) `end_places` (the window's close of places still open) keeps `bounded(CLOSE_WAIT)` around `remote.shutdown`, so on quit the `-O exit` can still go before a slow helper ended (by design of the bounded window close; not red, not changed). (2) review_S15 minor (forget's in-use notice wording while the helper is still in its ladder): with this fix the forget's removal runs only after the helper ended, so that case now needs a helper end past 10 s. (3) The original 4 tests did not go red in my 3 measured load runs (1 shell race in ~100-300 closes, each hit was absorbed before an assert); the mechanism was caught in the traces and is reproduced deterministically by the new tests.

## Progress
- Read inputs: 04_dev_LOAD-TIME.md split row LT-CLOSE (hypothesis not measured), review_LOAD-TIME.md, end_later / bounded / CLOSE_WAIT (remote/mod.rs), Session::shutdown (SHUTDOWN_DEADLINE 10 s), conn.rs Exit::Shutdown -> procs::cleanup ladder (HUP 1 s, TERM 4 s, KILL).
- Known failure text (qa-artifacts/FX-M/lib2.log): forget_live_place... `the helper had ended when its removal ran left: Some(Connected) right: Some(Closed)` -> remote.shutdown(true) had not returned inside CLOSE_WAIT (2 s) when end_later went on.
- Measurement: temporary trace (originals copied to qa-artifacts/LT-CLOSE/orig/) in end_later, conn.rs Shutdown, procs::ladder (members with comm, State, SigBlk/SigIgn/SigCgt, wchan, syscall at each stage). Runs m1 (3 related, burner), m2 (3 related under 12 burners each), m3 (full lib + 3 related in parallel); traces in qa-artifacts/LT-CLOSE/trace-m{1,2,3}.log.
- Measured (not the predecessor's fork/setsid hypothesis: `Command::spawn` returns after exec, so setsid is done before `track`):
  - Usual helper Shutdown: 30 ms - 1.5 s ("gone after HUP"); a /proc scan alone takes 200-500 ms under load.
  - The red case (m1 trace 1797100236931443, m3 trace 1797101717957595): the place's server shell is an interactive login bash (`-bash`, SigIgn 0x384004 = TERM ignored, SigCgt has HUP). The cleanup's one SIGHUP lands while bash is still starting (State R); bash notes it but does not act and then sits in readline's pselect (syscall 270, wchan do_select) for good. TERM is ignored, so only SIGKILL at 5 s ends it: `conn cleanup done 6.05 s`, `remote.shutdown returned after 2.07 s`/`end_later shutdown bounded done 2.0 s state Connected` -> end_later went on (uninstall, `-O exit`, login hang-up) while the helper still ran its ladder. That is exactly the failing assertions (`the helper had ended when its removal ran left: Connected`; close_hangs_up `[(true, false)]`).
  - A second SIGHUP while bash is in readline ends it (scratchpad experiment: a HUP at the prompt ends bash 5.2.21 at once, read or unread output).
- Root causes (two, both product):
  1. vr-server procs ladder: one SIGHUP is not a hang-up for a shell that takes it while starting (a real tty hang-up also wakes its read; the helper's signal does not). The TERM stage never reaches an interactive shell (TERM ignored), so it waits for SIGKILL at 5 s.
  2. vr-ide end_later: waits for the helper's Shutdown only CLOSE_WAIT (2 s) though the helper's ladder takes up to ~6 s by design (SEC-R20) and the call's own deadline is SHUTDOWN_DEADLINE (10 s); it then closes the link / removes the helper / hangs up the login while the helper still runs (SEC-S4 order broken).
- Instrumentation removed: mod.rs, procs.rs, conn.rs restored by cp, cmp identical, `git status` clean.

## Failure cases
- A shell that takes the hang-up while starting and then waits in its prompt (the measured bash race): test crates/vr-server/src/procs.rs::procs_a_shell_that_let_the_first_hang_up_pass_is_hung_up_again_before_sigkill (dash stand-in: first HUP only resets its trap, TERM ignored; oracle: ended by SIGHUP, not SIGKILL; no wall clock).
- A place whose helper end lasts past CLOSE_WAIT (program ignoring HUP and TERM, SIGKILL at 5 s): test crates/vr-ide/src/remote_lifecycle_tests.rs::close_waits_for_a_helper_whose_program_ignores_the_hang_up (oracle unchanged from close_hangs_up: at the backend close the login runs and the helper is Closed).
- The window closes while such a place is still ending (a call that does not return soon): test remote_lifecycle_tests.rs::the_window_close_does_not_wait_for_a_slow_helper_end (window keeps its bound; link closed without waiting for the SIGKILL).
- A helper that never answers Shutdown (hung link): the wait ends at SHUTDOWN_DEADLINE (the call's own deadline) on the worker, never on the UI thread; existing test a_hung_master_and_supervisor_do_not_hold_the_close + closing_a_place_on_a_hung_link_does_not_hold_the_window.
- Fork-before-exec fd copies (PAR-RED, LEGACY-FORK): n-a: no lock or fd is waited on here; the waits are on the helper's answer and process exit.
- PTY shell between fork and setsid missing HUP: n-a (measured): `Command::spawn` returns after exec (pre_exec setsid ran), `track` comes after it; the missed HUP is the shell's own startup race, covered above.
- Timing bounds under load on 8 threads: no oracle loosened; new oracles are event/exit-status based; the one wall-clock assert (`quit <= CLOSE_WAIT * 4`) is the existing window bound.
- Server or API (ownership, size limits): n-a, no request or record path changed. Files and shared data: n-a, no file written.

## Reuse
## Self-review
## Rule compliance
