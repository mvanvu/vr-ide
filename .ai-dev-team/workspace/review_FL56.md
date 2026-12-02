# Review FL56 (a8d2a34, team/fl56): APPROVED

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback. No tests re-run; I relied on the developer's logs.

## Files read
All six changed files, full diff: ai_switch_tests.rs, blame_column_tests.rs, dialog_tests.rs, orch/watchdog.rs, remote_lifecycle_tests.rs, ssh/tests.rs. I also read the product code behind the dialog change (vr-core document.rs:1236-1243, safe_replace.rs docs and `kept_error`) and ssh/config.rs caps.

## Per test
- **no_session_id**: root cause shown by analogy only. The brief's evidence is FL4's "timed out in until" log. The mechanism is sound: the limit event needs a quiet second on the loop's virtual clock, and a late pass leaves nothing to move that clock. `until_ticking` moves the clock at most twice, only after 100 ms of no change, and still fails at WAIT. The asserts (no `--resume`, no `--continue`, ACCT) are untouched, so what the test proves is kept. Not reproduced and not red-proofed (minor, accepted: the race needs a specific interleaving). Limiting it to one test, because the wider use broke `the_old_run_ends_before_the_new_one_starts`, is the right call.
- **blame cap**: reproduced (`["Blame annotations on"]`). It now waits for the notice, then keeps the 100 ms of ticks to prove it is not raised again. The "once" check is slightly weaker (a duplicate in the same tick as the first is still caught by the count, which is unchanged), but it is fine. Red-proofed.
- **watchdog stall_tick**: the hunk sits inside `pub(crate) mod tests` and only adds `before` and changes the first tick's argument. No product code changed. `before <= every child's start`, so the first tick sees no silence. `t0` is after the spawns, so `t0+150ms` is at least 100 ms past the silent child's last output, and the busy child is still far under its limit. Deterministic. Red-proofed.
- **remote_lifecycle disconnect**: reproduced and red-proofed. Waiting for the shell to answer before disconnecting removes the slow-start cause. The 10 s wait for `Closed` matches the product design: `CLOSE_WAIT` is a bound on the window, not on the helper's end. The `Closed` and `closes == 1` asserts and the /proc check are kept. The two `settle` changes wait for the state and the notice together, which is correct, because the notice asserts follow.
- **dialog save_as_to_own_path**: not a weakening. In the product, `safe_replace::Outcome::Kept` becomes `Written::Kept` with the error "...the other version was kept at <path>" (document.rs:1239-1241), and no prompt follows. The safe_replace.rs doc table lists this outcome ("Y kept at K, `Kept`"). The new branch needs a real conflict copy on disk (`!kept.is_empty()`) and the "kept at" notice, and `assert_no_lost_write_swapping` still runs on every iteration with the copies. A refusal that ends with neither the prompt nor a copy still fails. Not reproduced here, but the cause comes from two earlier lib logs.
- **ssh sec_s11**: the content asserts (first alias "ok", `len == MAX_ALIASES`, FIFO config gives empty) stay. A FIFO or /dev/zero read that does not end still fails the test (or hangs it, as before), and the 1 MiB `take(MAX_FILE_BYTES + 1)` read in config.rs stays tested. The loss: a finite slowdown between 200 ms and 5 s (for example a quadratic parse) no longer fails. Minor, and acceptable for a hang detector. Reproduced (756 ms) and red-proofed.
- **extras**: the slow-blame bound of 20 s is below the other tab's 30 s sleep, so a real wait still fails. The lifecycle `settle` changes are covered above. `closing_a_team_tab_*` now uses `CHECK_WAIT` (60 s, the existing constant) for waits that run a git clone. All are consistent with FL4. The one unfixed flake the notes list (`closing_a_team_tab_during_its_busy_retry_starts_nothing`, `ensure_tries() == None`) is out of scope.

## Findings
None blocking.
- minor: `ssh_tests::sec_s4_fifty_listed_hosts_run_no_probe` has the same 200 ms flaw (failed at 815 ms in the baseline). The notes left it unfixed; take it next.
- minor: no_session_id has no red proof; this is a known limit that the notes disclose.

## Rule check FL56
| Rule | Result |
|---|---|
| Test-only change, no product code | Pass (diff confined to test files and the watchdog tests module) |
| Each fix keeps its test's claims | Pass |
| No `|| true` / `&& false` weakening | Pass (per the developer's grep; none seen in the diff) |
| Deadlines, not fixed sleeps, for the waits added | Pass |
