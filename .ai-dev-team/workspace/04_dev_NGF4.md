# NGF4 Gate fix: vr-core dir_watch tests red under full-suite load
- Files changed: crates/vr-core/src/watch.rs (tests module only; no production code, no goldens).
- Tests added / changed:
  - helper `events(rx, n)`: waits up to `LATE` (10 s) for the `n` expected events, then adds whatever else arrives within `TAIL` (500 ms = two 200 ms debounce windows + a tick). Used in place of the fixed `collect(rx, 700 ms)` / `collect(rx, 600/900 ms)` windows wherever an event is expected. The exact-list `assert_eq!` stays, so a wrong, merged, extra or missing event still fails; a late one does not.
  - `dir_watch_of_ten_thousand_subdirs_is_one_watch_and_fast` renamed `..._and_no_walk`: the two 50 ms time bounds are replaced by `ListProbe` (access times of the dir and its first and last subdir are set to 2001; any `readdir` moves them to now, a `stat` / `open` / lookup does not). The inotify watch count (`== 1`, then `== 0`) stays. `ListProbe::assert_live` lists the dirs at the end and fails if the file system does not record listings (`noatime`), so the probe can never pass vacuously.
  - The silence asserts (`collect(rx, 600 ms) == []`) are unchanged.
- Deviations from the plan: none. The oracle change is the reviewer's to agree with in writing (D-NOAI-8 note: a weaker oracle needs it); I hold it is not weaker, see Self-review.
- Out-of-scope issues noticed: the `first(rx, 1 s)` asserts in other watch tests keep a 1 s bound; they did not fail at the gate or in any load run here, so they are left as they are.

## Cause
Not a watcher defect. Under load the whole test process is stalled (CFS bandwidth throttling of its cgroup, or plain CPU starvation), so:
1. `watch_dir` (one `inotify_add_watch`, < 2 ms of work) can straddle a stall and measure 100-300 ms (gate: 1.17 s) against a 50 ms bound.
2. An event that the kernel queued and the debouncer delivered arrives after the test's fixed 700 ms window, so the window ends with `[]`.
Evidence that (2) is a delay and not a loss: with the same load, the fixed tests print `late events: waited 746-899 ms for 1, got [Created(..)/Modified(..)/Removed(..)]` - the exact expected event, just after the old window (green-cpu.log, green-final.log). A real loss (mutation M2: `Created` dropped in `translate`) still fails, after 10 s, with `left: []` (mutation.log).
Failure cases from the brief ruled out as causes: see `## Failure cases`.

## Progress
- Read crates/vr-core/src/watch.rs, notify 9.0.0 inotify add_watch (NonRecursive = one inotify_add_watch, no walk), notify-debouncer-full 0.8.0 (Linux RecommendedCache = NoCache).
- Baseline copy: qa-artifacts/NGF4/watch.rs.base (== 0f8dce3).
- Idle-ish load, 32 CPU hogs + fsync writer, and the run-heavy scope at memory.high did not reproduce (red-base.log, red-load1.log, red-load2.log: watch_dir 1-3 ms, all green).
- Reproduced with CFS bandwidth throttling of the test's own scope (`under-load.sh <bin> 3 <log> 2 0 - 50% 2s`: CPUQuota 50 %, cpu.max `500000 1000000`, 2 hogs in the scope): base binary round 3 red with the gate signature (red-cpu.log).
- Wrote the fix (`events`, `ListProbe`); dropped an intermediate schedstat/majflt diagnostic (CFS throttling does not show as run-queue wait, so it reported 0 ns during real stalls).
- Mutation run (mutation.log), restored by `cp` from the copy and `cmp` = same.
- Session restart; continued: rebuilt from the tree, green 3 rounds under the red load, base 10k test red under tight throttling, fixed 10k test green under the same, rustfmt, clippy.

## Commands run (trimmed; heavy steps through run-heavy, one at a time, CARGO_TARGET_DIR=qa-artifacts/NOAI/target)
Red (base binary built at 0f8dce3, unchanged tests):
- red-cpu.log (`under-load.sh vr_core-base-test 3 red-cpu.log 2 0 - 50% 2s`, cpu.stat nr_throttled 31/31):
  ```
  round 3: revert_to_our_saved_content_is_reported  watch.rs:607  left: []  right: [Modified(".../a.txt")]
           unwatch_dir_stops_events_and_keeps_file_watches  watch.rs:819  left: []  right: [Modified(".../open.txt")]
           dir_watch_reports_entry_create_modify_rename_remove  watch.rs:754  left: []  right: [Created(".../sub")]
  test result: FAILED. 179 passed; 3 failed; 2 ignored
  ```
- red-10k-tight.log (`under-load.sh base-10k.sh 8 red-10k-tight.log 4 0 - 5% 100ms`, cpu.max `5000 100000`): 6 of 8 rounds red on the time bound with no walk:
  ```
  watch_dir took 96.380112ms / 198.99208ms / 98.133809ms / 97.866222ms  (watch.rs:840)
  unwatch_dir took 198.515075ms / 296.056581ms                         (watch.rs:845)
  test result: FAILED. 0 passed; 1 failed ... (rounds 1,3,4,5,7,8)
  ```
- red-10k.log (previous session, CPUQuota 10 %/1 s, 21 rounds): all green, watch_dir ~1 ms (a 1 s period rarely splits a 1 ms call; the 100 ms period does).

Mutations of the fixed tests (mutation.log, both in one run, then restored with `cp` + `cmp` same):
- M1 (watch_dir lists its directory, 10,000 entries): `watch_dir listed left: ["/tmp/.tmp6yeteu"] right: []` while that walk took only 2.18 ms - under the old 50 ms bound, so the old oracle let this walk through.
- M2 (`Created` dropped in translate): 3 dir_watch tests red after 10 s, `left: []`.
- `test result: FAILED. 2 passed; 4 failed; ... 178 filtered out; finished in 11.10s`

Green (final tree; binary rebuilt from it, build-chain.log `build=0`):
- green-final.log (same load as red-cpu.log, 3 rounds in a row, cpu.stat nr_throttled 33/34):
  ```
  round 1: late events: waited 746.983181ms for 1, got [Modified(".../open.txt")]
           test result: ok. 182 passed; 0 failed; 2 ignored; finished in 10.58s
  round 2: late events: waited 850.563156ms for 1, got [Created(".../a.txt")]
           late events: waited 798.930108ms for 1, got [Removed(".../b.txt")]
           test result: ok. 182 passed; 0 failed; 2 ignored; finished in 10.99s
  round 3: late events: waited 851.265607ms for 1, got [Modified(".../open.txt")]
           test result: ok. 182 passed; 0 failed; 2 ignored; finished in 10.47s
  ```
  Each late event is beyond the old 700 ms window, so each of these rounds would have been red before the fix.
- green-cpu.log (previous session, `.fix` version, same load): 3 rounds `ok. 182 passed`.
- green-10k-tight.log (fixed 10k test, same tight load as red-10k-tight.log, 8 rounds): 8/8 `ok`, including stalls the old bound failed on: `watch_dir ... took 197.85795ms`, `298.83812ms`, `99.477645ms`, `99.00144ms`; `unwatch_dir took 99.760537ms`, `97.736705ms`, `99.665343ms`.
- The `panicked at testutil.rs / transaction.rs` lines in every log are `#[should_panic]` tests of those modules (their rounds end `ok`).
- `rustfmt --edition 2024 --check crates/vr-core/src/watch.rs`: exit 0, no output (fmt.log).
- clippy.log `cargo clippy -p vr-core --all-targets -- -D warnings`: `Checking vr-core v0.1.0 ... Finished dev profile [unoptimized + debuginfo] target(s) in 1.54s`, no warnings (exit 0).
- `cmp crates/vr-core/src/watch.rs qa-artifacts/NGF4/watch.rs.fix`: same (the tree is the version tested and mutated from).
- Nothing left running: `pgrep -af 'under-load|rounds.sh|base-10k|fix-10k|vr_core-|chain.sh'` empty after the last run; under-load.sh kills its own hog process groups and removes its io file; no background task left.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| wait for an expected event with a bound | crates/vr-core/src/watch.rs tests (`collect`, `first`), capabilities.md | none waits for a count then tails; added `events` next to `collect` |
| prove "no directory listing" without timing | capabilities.md, `grep -rn "accessed()\|set_accessed" crates` | none; added `ListProbe` in the watch tests (test-only, not indexed) |
| inotify watch count of a watcher | watch.rs tests | reused `inotify_watches` |

## Failure cases
- shared debouncer/watcher state between tests in one process: n-a: each `Watcher::new` owns its own notify `INotifyWatcher` (own inotify fd, own event-loop thread), its own debouncer thread and `Scope`; `inotify_watches` already asserts no two inotify instances watch one test dir; nothing static in watch.rs (`grep -n static crates/vr-core/src/watch.rs` = none).
- inotify limits: n-a as the cause: max_user_watches 65536, max_user_instances 128; a limit makes `watch_dir` return `Err` (MaxFilesWatch) or deliver `FsEvent::Error`, not a late `Ok` or a missing Created; the failing tests got `Ok` and `[]`, and the expected event arrives later (green-final.log).
- time bounds under load: test crates/vr-core/src/watch.rs::dir_watch_of_ten_thousand_subdirs_is_one_watch_and_no_walk (`ListProbe` + watch count; red by walk mutation M1 at 2.18 ms; green under 100-300 ms stalls that fail the old bound).
- event coalescing by the debouncer: n-a as the cause: the missing event is the only write after a >= 600 ms quiet window, so nothing could merge with it; the exact-list asserts stay, so an extra or merged event still fails.
- missed vs. late event under load: test crates/vr-core/src/watch.rs::dir_watch_reports_entry_create_modify_rename_remove, ::dir_watch_ignores_deeper_levels_and_adds_no_watch, ::dir_watch_does_not_follow_symlinked_dirs (through `events`): a lost event still fails (M2), a late one passes and is logged with its delay.
- file system that does not update access times (noatime): test crates/vr-core/src/watch.rs::dir_watch_of_ten_thousand_subdirs_is_one_watch_and_no_walk (`assert_live` fails it instead of passing vacuously; /tmp here is tmpfs without relatime/noatime in its options, so every listing updates atime; under relatime an atime 24 h+ old is updated too, which is why the probe sets 2001).

## Self-review
- Scope: only the tests module of crates/vr-core/src/watch.rs; production code unchanged (`git diff` touches lines after `mod tests`).
- Is the 10k oracle weaker? No. The old bound caught a walk only when it cost > 50 ms; M1 shows a real 10,000-entry listing at 2.18 ms that the old bound passes and `ListProbe` fails. Any walk (std, walkdir, notify Recursive, a file-id cache) starts with a `readdir` of the root, which the probe sees regardless of load. Per-subdir watches are still caught by `inotify_watches == 1`. What it no longer catches: a slow non-listing `watch_dir` (e.g. a sleep); that is not a walk, and the brief's guard is "O(1), one watch, no walk".
- Is the event oracle weaker? The wait for an expected event grows from 700 ms to 10 s; extras are still caught within `TAIL` 500 ms after the last expected event. Without load the first event comes at ~200-250 ms (one debounce window + tick), so the window for extras after it (500 ms) is at least the old one (~450 ms). Absence asserts are unchanged; under load an event missed by a silence window shows up in the next `events` call and fails there.
- `ListProbe::new` asserts the reset took, so a probe that never set the old time cannot pass.
- Debug output only above 700 ms (`late events: waited ...`), to keep normal runs quiet and show delays in load runs.
- Comments say why (load stalls, why access times), no bug history.
- USER-21: test data are the tests' own temp dirs and `d00000..d09999`; the notes quote no other project (the run-heavy header lines in the raw logs are not copied here).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-3 | pass | red: red-cpu.log (3 watch tests `left: []`, gate signature), red-10k-tight.log (6/8 time-bound red, no walk), mutation.log (M1 walk caught at 2.18 ms, M2 lost event caught); green: green-final.log 3/3 `ok. 182 passed` under the red load, green-10k-tight.log 8/8 |
| BASE-11 | pass | no checkout/restore/stash/switch; mutations undone with `cp` from qa-artifacts/NGF4 copies |
| BASE-14 | pass | long runs as one background task with a completion monitor, no sleep loop in the foreground |
| BASE-15 | pass | no pkill/killall; under-load.sh kills only its own setsid process groups by pid |
| BASE-38 | pass | rustfmt check on crates/vr-core/src/watch.rs only |
| BASE-51 | pass | watch.rs.base / watch.rs.fix copied before mutations; restored with `cp`; `cmp` tree vs watch.rs.fix same |
| BASE-54 | pass | logs, scripts and copies only in qa-artifacts/NGF4; target qa-artifacts/NOAI/target; test binaries and the io load file removed |
| COST-5 | pass | nothing left running (pgrep empty; hogs and writer gone) |
| COST-15 | pass | no goldens regenerated |
| COST-26 | pass | related tests only: vr-core lib target (the gate's red set) and the 10k test; no workspace suite |
| USER-20 "Rust builds never run in parallel ... heavy_slots stays 1 (one compiler process at a time machine-wide for this project)" | pass | build, clippy and every test-binary run went through run-heavy, one after another in one chain |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company. Examples use neutral placeholders: example.com, host.example, id_example, user@example.com, project-a." | pass | test data are temp dirs and generated names; notes name no other project, host or account |
n-a: BASE-1, BASE-2 (test-only change, no contract) · BASE-7 (no commit; the leader commits)

## Quick pass 1
Added `assert_eq!(listed.read(), Vec::<PathBuf>::new(), "listed later")` after the 300 ms `collect` and before `assert_live()` in `dir_watch_of_ten_thousand_subdirs_is_one_watch_and_no_walk` (crates/vr-core/src/watch.rs). Test-only.
- BASE-3 evidence (quick pass): mutation (background thread reads the root dir after 100 ms) failed with `listed later left: [root]`; reverted with `cp` from the qa-artifacts/NGF4 copy (`cmp` same); then `cargo test -p vr-core --lib dir_watch` 6 passed.
- BASE-38 evidence (quick pass): `rustfmt --edition 2024 --check crates/vr-core/src/watch.rs` ok.
