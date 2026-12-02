# Review S4c: APPROVED

Files read: crates/vr-ide/src/remote_file_tests.rs (whole diff, read). Production untouched. `grep -nE '\|\| true|&& false'` on the diff: empty.

1. quiet: it ends on pending==0 or an open dialog. A job that never applies while a dialog opens is not hidden: tests that need the job done still assert it afterwards (settle on pending==0 or the outcome on disk), and a never-finishing job without a dialog fails after 20 s with notices. The 20 s bound matches the existing settle bounds (10-20 s); it is a deadline, not a sleep. OK.
2. Link/HELD: cut sets HELD, heal clears it, kill does not (a killed link answers fast with an error, so quiet ends). Every late test cuts before the late step, so quiet is a no-op there and the JOB_WAIT path is forced as before; the late tests' assertions (pending counts, "waits for the earlier server call", asked.elapsed()<2s) are unchanged. thread_local is per test thread. OK.
3. BASE-45: the rename test goes from a timing-dependent return value to the outcome. It is not a loosening: Ok(Some(b)) or Ok(None) are the only valid returns (Ok(None) is the documented late answer), and the test adds server-side checks (b.txt exists, a.txt gone) beside the unchanged tab-path check. The Vietnamese snapshot test now waits for pending==0 before drawing, so the screen no longer depends on a transient line. Nothing else weakened.
4. Evidence: red 16/45 at load 72; green 10/10 at 16 loops plus the 10/10 niceequal set; unloaded 45 passed; related 222 and remote_guard 11 passed; fmt/clippy clean. The cause analysis (every un-cut helper) matches the red failures found. The 64-loop green is missing, but the load starved other slots, so stopping it was reasonable. Acceptable. Non-blocking: one 64-loop run when the machine is idle.
5. Production unchanged, grep empty. OK.

Non-blocking note: the 2 s "never waits on a hung link" bound in explorer_operations_never_wait stays timing-sensitive under extreme load; correctly left out of scope.
