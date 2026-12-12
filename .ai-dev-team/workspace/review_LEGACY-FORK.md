# Review LEGACY-FORK (commit 3e6bc396, team/legacy-fork)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[minor] crates/vr-ide/src/legacy/tests.rs:18-34 — `flock_free` compares `st_dev` with the device `/proc/locks` prints; the two differ on btrfs (and on overlayfs with xino) (uncertain: depends on where TMPDIR is)
Scenario: TMPDIR on a btrfs subvolume. `stat` gives the subvolume's anonymous device, but `/proc/locks` prints `i_sb->s_dev`, so no line ever matches and `flock_free` is always true. The proof test then fails at :327 on every run ("the child forked meanwhile holds a copy"). It fails loudly and never passes falsely, but it stays red on that machine, and `let_go` turns into a no-op in the 4 changed tests, so their parallel red comes back. CI (ubuntu-24.04, ext4) and this host (`/tmp` on tmpfs) are not affected.
Fix: match on the inode field alone (`… .nth(4).and_then(|f| f.rsplit(':').next()) == Some(ino)`). A different file that happens to share the inode number can only make the wait longer or fail it, never pass it. Or keep the device check and fall back to inode-only when no FLOCK line in `/proc/locks` has this file's device.

No blocker or major findings.

## Checked claims

- **Product verdict: "test isolation, not a product defect" holds.** I traced every path that takes a lock. `remove_team_with` takes `team/.lock` once (mod.rs:396), and `at_start` calls it once per process (main.rs:147 → `start`). `read_accounts` (leftovers.rs:462) and the `FileSet` loop (:558) take each AI lock once per `remove_with`. `remove_with` runs once: from `Step::Remove`, or from `start_removal` after the user's answer, and that path is only reached through `Step::Ask`, after `at_start` has already let go of `team/.lock`. The Ask path calls only `survey`/`found` (:221, :294), and neither takes a lock. No user path takes a lock again right after letting it go. Across processes, the only effect is that a second window has to wait out a contention that already exists, for up to the fork-to-exec gap; the result is still a silent `Kept` or a skip that says so, and the next start retries. Optional hardening, not a finding: `session.rs:916` calls `unlock()` before dropping, which frees the lock even while a forked copy is open. `FileSet::let_go` and the `drop(lock)` in `remove_team_with` could do the same.
- **Oracles not loosened.** No assertion in the 4 tests changed, and each scan wrapper returns the same `InUse`. `let_go` reads `/proc/locks` and opens no fd. A lock this process keeps (a leaked fd) stays listed, so the test fails after 2 s. A missing file counts as free, which is right for lock files a pass unlinks (the next pass takes a new inode). The field parse is right for normal lines and `->` waiter lines (FLOCK, ADVISORY, mode, pid, then dev:inode as `%02x:%02x:%lu`). Red evidence checked: `red_nowait.log` fails these 4 tests at 100 ms, and `red_cloexec.log` fails the proof test with "still locked 2 s after", with `sleep 6` stopped by run-heavy afterwards.
- **No hang.** `eventually` gives up after 2 s. `child_paused_before_exec` gets EOF if the spawn panics, because `tell` is dropped during unwind. The children run `/bin/true` or `sleep 6` and are joined. After a failed assertion the JoinHandle is dropped, and a detached `sleep 6` ends by itself.
- **Effect on other tests.** No other lock check in the lib is unhardened against these forked copies: `free_to_take` (legacy/tests.rs:1015) only asserts *held*; the `hold`/shared takes at :206, :423, :725, :992, :1207 and :1264 are first takes on fresh tempdirs; `ssh/tests.rs::list_lock_free` and the session/cleanup checks wait with `eventually`; the product `RUN_LOCK_WAIT` (1 s) and `ssh/recent` retry for longer than the longest new pause (500 ms); `fsx.rs:848` blocks and so only waits. Other effects are not lock checks and are not filed. Pipe EOF can arrive up to 100 to 500 ms later in tests running at the same time. A real-/proc scan can see a pre-exec copy of the test process, but only with fds the parent also has open.
- **USER-21.** The diff contains no names of projects, hosts, accounts or companies. Its only placeholders are paths of the existing fixtures.

## Files read
- crates/vr-ide/src/legacy/tests.rs — read (the whole diff, plus the helpers `hold`, `free_to_take`, `real_scan_of` and the other `hold` call sites)
- To follow callers and callees: legacy/mod.rs (try_lock, remove_team_with, lock_team, at_start, start, start_removal, answer), legacy/leftovers.rs (read_accounts, FileSet, remove_with), session_tests.rs (child_paused_before_exec_of, eventually), cleanup/lock.rs, cleanup/procscan.rs (scan_in, uses), ssh/tests.rs:630-645, session.rs:900-920, commands/dialog.rs:260

## Rule check LEGACY-FORK
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 1 file changed, legacy/tests.rs; product code untouched |
| BASE-6 | pass | the added comments say what the code does; none tells history |
| BASE-16 | pass | reuses `eventually`, `child_paused_before_exec[_of]` and `hold`; `flock_free` is new because `list_lock_free`/`free_to_take` open the file |
| BASE-32 | pass | the module rule "taken exclusive without waiting first" is kept; D-CI-4 is not affected |
| BASE-42 | pass | no parallelism, timeout or retry setting changed; the new waits stop at 2 s |
| BASE-3 | pass | red1.log and red_nowait.log (4 red), red_cloexec.log (proof test red) |
| BASE-51 | pass | mutations made on copies (mod.rs.orig, tests.rs.orig) and restored with `cmp` |
| BASE-50 | pass | reviewer wrote no project files (only this report) |
| USER-21 | pass | no real names in the diff |

n-a: BASE-2, BASE-9, BASE-27, BASE-47 (no contract, input, shared data or computed value) · BASE-8 (no dependency change; rustix already in use) · COST-* (self-attested; run-heavy evidence is in the notes)

APPROVED LEGACY-FORK (1 minor)

## Quick-pass re-check

Diff 3e6bc396..ef0b5399, `flock_free` only. Parse check: after `skip_while(!= "FLOCK")` the iterator starts at FLOCK, so `nth(4)` is the `maj:min:ino` field for normal and `-> FLOCK` lines alike (the `->` is skipped by skip_while). `rsplit(':').next()` is the inode, printed in decimal, compared with `m.ino().to_string()`. POSIX/OFDLCK lines contain no FLOCK and are ignored. Inode-only matching can only add false "held", so the helper can only wait longer or fail, never pass falsely. Review minor resolved.

Note (not a finding, uncertain): on overlayfs without xino the inode shown in `/proc/locks` may also differ from `st_ino`; that case would still read as free. Not reachable on CI (ext4) or this host (tmpfs).

## Rule check

| Rule | Result | Note |
|---|---|---|
| Review minor resolved | pass | device mismatch no longer matters; inode parsed correctly |
| Test oracle not loosened | pass | mismatch direction is wait longer or fail; assertions unchanged |
| USER-21 | pass | comment names only filesystem kinds, no user projects, hosts or accounts |

APPROVED: the minor is resolved, the inode parse is correct for normal and `->` lines, and the oracle is not loosened.
