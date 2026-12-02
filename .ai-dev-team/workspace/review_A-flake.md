# Review A-flake

Verdict: APPROVED (1 minor)

Tools available: Read, Bash (read-only use), Write (this verdict only), Skill, SendMessage, SubagentHandback.

## Files read
- crates/vr-ide/src/ai/away.rs: read (diff, and also state_of, update_state, write_state, load, save, flush, set, tick)
- crates/vr-ide/src/ai_away_tests.rs: read (diff, and also helpers away_app, state_file, ms; WAIT and pass from ai_tests.rs)
- qa-artifacts/A-flake/away.rs.pre-fix: matches master byte for byte. away.rs.fixed: matches HEAD byte for byte.

## Answers to the brief
1. Root cause is right. `update_state` opens the lock with std `OpenOptions`. On Linux, std always adds O_CLOEXEC, and `custom_flags(nofollow())` does not remove it. So the fd is CLOEXEC, but a child forked by another test thread still holds a copy of the open file description until it execs. flock belongs to the description, so the lock outlives the parent's `drop` for that instant. `NonBlockingLockExclusive` then fails and `Wrote::Later` is the designed result. This is the same class as the P4-2t team_cleanup flock timing.
2. The unlocked read is safe. `write_state` writes a temp file, fsyncs it, then renames it (away.rs:636-653). A reader opens either the old inode or the new one in full, so there is no torn or partial read. `state_of` also handles a file that vanishes between its two looks. There is no double count: while `owed_toggle` is pending, `flush` returns before writing `owed_denied` (away.rs:763-765), so `owed_denied` is not in the file yet. A write from another window that lands between the read and the notice makes the notice undercount by that amount. That is harmless: the count is used only in the `away.off` / `away.off_restart` notice text (away.rs:816-845), and `app.away.denied` is not changed. The deferred write later computes file + owed under the lock and stores that value. No decision reads it.
3. USER-13: pass. Code now picks the count from the shared file instead of depending on how the lock race turns out. No model or user decision is involved.
4. BASE-45: pass. Every original `assert!` / `assert_eq!` is kept unchanged. The added loops are bounded by `WAIT` (10 s, ai_tests.rs:19) with 5 ms sleeps, and they only spin while the condition is false. `pass(&mut b, now + SYNC_GAP * 2)` keeps the "B follows the file" assertion. B is now ticked inside the first loop, so a plain `now` could fall inside the 1 s `SYNC_GAP`. Moving the clock forward one sync period is the designed behavior, not a weaker check.
5. Red proof is credible; not re-run, per the no-builds rule. The pre-fix artifact equals master. In the new test, A writes its 1 first, from `add_denied` with a free lock, so `a.away.denied == 1`. B then writes 3 and the loop does not run. With the test holding the lock, the pre-fix `set(off)` reports `app.away.denied` = 1, which matches the claimed "1 prompts were refused".
6. The `|| true` / `&& false` grep over added lines is empty (exit 1).
7. `hostile_files_never_stop_the_start` is not related. It times out in `Env::settle` (plugin_installs_tests.rs:704-714), waiting for `team_start` to drain. The diff changes only the off branch of `away::set` and away tests. Neither runs in that test, and the change adds no lock or blocking. It is load timing; it passed when run alone.

## Findings
1. [minor] crates/vr-ide/src/ai/away.rs:811-813: stale comment.
   The comment above `owed_toggle = Some(on)` still says the summary is "this window's alone when the write waits". The new lines 817-825 do the opposite.
   Scenario: a reader trusts the comment and "simplifies" the new branch away, which brings back the "1 prompts" undercount.
   Fix: change it to "...as the file holds it (when the write waits: the file read without the lock plus what this window still owes)".

## Rule check A-flake
| ID | Status | Evidence |
|---|---|---|
| USER-13 | pass | The count is decided by code from the file (away.rs:817-825). |
| USER-2 | pass | Code and comments are in English. |
| BASE-45 | pass | All original assertions are unchanged; the waits are bounded by WAIT = 10 s. |
| BASE-19 | pass | The notes file has progress lines (written late, as the notes say). |
| BASE-51 | pass | The pre-fix artifact equals master and the fixed artifact equals HEAD (diff checked). |
| D137 | n-o | No new user-facing text. |
| D125 | pass | No account or state stores were read by the developer or by this review. |
