# Review NGF4 — dir_watch tests: wait for expected events, ListProbe instead of time bounds (4021683)

Tools available: Read, Bash (read-only use), Write (team workspace only), Skill, SendMessage, SubagentHandback.

Scope: the commit changes only `mod tests` of crates/vr-core/src/watch.rs (`mod tests` starts at line 460; every hunk is at line 480 or later). No production code changed. The committed file matches qa-artifacts/NGF4/watch.rs.fix byte for byte.

## Findings
[minor] .ai-dev-team/workspace/qa-artifacts/NGF4/mutation.log — the mutation run used an earlier version of the test text
Scenario: mutation.log prints `late events: 1 took 10.0s: []` and fails the ListProbe assert at watch.rs:832. The committed helper prints `late events: waited … for 1, got …`, and the assert is at line 831. So M1 and M2 ran against a draft, not against the committed tests. The two versions differ only in the log line and a one-line shift, and the green runs (green-final, green-10k-tight) do use the committed file, so the oracle evidence still holds.
Fix: none needed for this task. In future, rerun the mutations after the last change to the tests.

[minor] crates/vr-core/src/watch.rs:836-838 — the last `listed.read()` runs before the 300 ms silence window
Scenario: a walk started on a background thread after `watch_dir` returns, for example by a cache filling itself lazily, could begin after the read at line 836. `assert_live` then lists the directories itself, so the probe never sees that walk. The old oracle did not catch this case either, so nothing is lost.
Fix (optional): add `assert_eq!(listed.read(), Vec::<PathBuf>::new(), "listed later")` after the `collect(&rx, 300 ms)` and before `assert_live()`.

## Oracle change: agree
Defect classes the old tests guarded:
- **Walk of subdirs**: stronger now. A per-subdir watch is still caught by `inotify_watches == 1`, then `== 0`. Any walk starts with a `getdents` call on the root, which updates its atime. M1 shows a full listing of 10,000 entries that took 2.18 ms; the old 50 ms bound let it through, and ListProbe fails it.
- **Can ListProbe pass vacuously?** No:
  - `set_times` also sets ctime to now, and the atime (2001) is older than ctime and older than 24 h. Both conditions make relatime update the atime on the next listing.
  - `new()` asserts that the reset took effect.
  - `assert_live()` turns noatime and nodiratime into a failure, not a pass.
  - tmpfs records atime.
  - The probed directories sit inside the test's own tempdir. No other test touches them, and the probe's own helpers (`inotify_watches` reads /proc and runs `stat`; `canonicalize` only looks up paths) do not list them.
  - The remaining risk goes the other way: an external indexer that lists /tmp would make the test fail, never pass falsely.
- **Lost events**: still fail, after the 10 s wait instead of 0.7 s (M2 shows `left: []`).
- **Extra or merged events**: the exact-list `assert_eq!` stays.
  - An extra event fails whether it arrives first or within the 500 ms tail. On an idle machine the window for extras ends about 700-750 ms after the action, the same as the old 600-900 ms window. A follow-up debounce batch comes within DEBOUNCE plus one tick (about 250 ms) of the first.
  - Merged events: `events(rx, 2)` waits out the 10 s and then fails.
- **Events after unwatch**: the silence asserts are unchanged. If a leaked event arrives late, the next `events()` call receives it, first or in its tail, and fails.
- **What the new oracle no longer catches**:
  - A slow `watch_dir` that does not walk.
  - Dir-watch events that arrive 0.7-10 s late.
  For latency, `watch_modified_event` still requires the first event within 1 s, on the same debouncer and the same `DEBOUNCE`. The code has no poll fallback. notify's PollWatcher defaults to a 30 s interval, so even a fallback to it would exceed 10 s. Neither test was written to guard a latency requirement: the spec guard is "O(1), one watch, no walk", and the failure is "reported, not lost". So 10 s is acceptable, and the `late events` log keeps delays visible.

## Files read
- `git show 4021683` (crates/vr-core/src/watch.rs, tests module)
- crates/vr-core/src/watch.rs:140-160, 195-215 (watch_dir contract), 460-600, 755-780 (helpers, `first` latency test, `inotify_watches`)
- .ai-dev-team/workspace/04_dev_NGF4.md
- .ai-dev-team/workspace/qa-artifacts/NGF4/{red-cpu.log(.env), red-10k-tight.log, mutation.log, green-final.log, green-10k-tight.log, watch.rs.fix}

## Rule check NGF4
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | Red: red-cpu.log, base binary under 50 % CPU throttling (31/31 periods throttled), 3 tests `left: []` at watch.rs:607/754/819, the gate signature; red-10k-tight.log, 6 of 8 rounds red on the 50 ms bound (96-299 ms, no walk). The new oracle catches real defects: mutation.log, M1 walk caught by ListProbe and M2 lost event caught (`left: []` after 10 s); this ran on a draft of the tests, see the minor finding. Green: green-final.log 3/3 `ok. 182 passed` under the red load, including late events of 747-851 ms; green-10k-tight.log 8/8 ok with stalls of 99-299 ms. |
| Test oracle integrity | pass | See "Oracle change: agree" above. |
| USER-21 | pass | The commit message, code comments, test data (tempdirs, `d00000..d09999`) and 04_dev_NGF4.md name no other project, host, account or company. |
| COST-31 | pass | The failure cases in the notes match the diff (shared state, inotify limits, time bounds, coalescing, missed vs late, noatime); none is marked n-a while the defect is present. |

Superseded by the re-check below.

## Re-check round 1 (47fe49a)
Diff: one line, `assert_eq!(listed.read(), Vec::<PathBuf>::new(), "listed later")` in crates/vr-core/src/watch.rs:838. It sits after the 300 ms `collect` and before `assert_live()`, as the second minor finding asked. It is test-only and changes nothing else.
- Minor finding 2 is fixed. A walk that starts after `watch_dir` returns and runs during the 300 ms quiet window is now caught. A walk that starts later than that is still not caught, and the old oracle did not catch it either.
- Nothing new is opened. The line only adds a check, so the oracle cannot get weaker. It still runs before `assert_live()`, so the probe's own listing cannot set it off. The silence window is unchanged.
- Red proof: 04_dev_NGF4.md quotes it (a background thread lists the root after 100 ms, and the test fails with `listed later left: [root]`; green: `dir_watch` 6 passed). No raw log of that run was saved in qa-artifacts/NGF4. For a single added assert this is acceptable, and I do not file it.
- Minor finding 1 (mutation.log predates the final test text) is unchanged. It needs no fix.

| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | Red and green are quoted in 04_dev_NGF4.md:110-111. The diff can only add failures. |
| USER-21 | pass | The commit message and the assert text name nothing outside the project. |

APPROVED
