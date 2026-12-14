# LT-GITMISC measure then fix or close: blame_column_tests waits under load, EMFILE in a git run, git spawn cost per request; failed path lookups in `Repo::relative` and a server EIO on OpenRoot
- Worktree: /home/rainy/DEV/vr-ide/.worktrees/lt-gitmisc (branch team/lt-gitmisc at 02838a8b)
- Files changed: `crates/vr-git/src/repo.rs`, `crates/vr-git/tests/exec.rs`, `crates/vr-remote/src/git.rs`, `crates/vr-remote/tests/git.rs`, `crates/vr-ide/src/blame_column_tests.rs`
- Tests added: `crates/vr-git/tests/exec.rs::a_failed_lookup_of_a_file_folder_is_an_error_not_a_path_outside_the_repo`, `crates/vr-remote/tests/git.rs::git::canonicalize_maps_a_passing_server_io_error_to_an_error_and_a_lasting_one_to_none`; changed: `blame_column_tests::a_busy_git_folder_never_keeps_a_slow_blame_from_showing` (bound 12 s -> `git_tests::WAIT`)
- Commands run + result (trimmed output): see `## Evidence`.
- Deviations from the plan (with reason): the spawn-cost item is measured and split: the fork path CLOSED by numbers (Measurement 11); the repeated HEAD read in `ahead_behind` was tried and reverted because its fix changes the oracle of `remote_git_tests.rs`, not in this row -> proposed row (see `## Summary`). EMFILE closed without a code change (cause measured: per-user inotify limit under 3 parallel 32-thread test runs).
- Out-of-scope issues noticed: see `## Summary`.

## Progress
- step 1: read the board row, LT-GIT notes (out-of-scope lines 8-12), LT-GITDISC notes + review, vr-git repo.rs (`relative`, `canonical_lenient`), exec.rs, cmd.rs (`spawn`, `driver_config`), worker.rs (errors never cached), vr-remote git.rs (`unresolvable`), vr-server `rpc_io` / `open_root`, blame_column_tests.rs, git_tests.rs `wait`/`WAIT`.
- step 2: originals copied to `qa-artifacts/LT-GITMISC/orig/` (BASE-51).
- step 3: red tests written for (a) `crates/vr-git/tests/exec.rs::a_failed_lookup_of_a_file_folder_is_an_error_not_a_path_outside_the_repo` and (b) `crates/vr-remote/tests/git.rs::git::canonicalize_maps_a_passing_server_io_error_to_an_error_and_a_lasting_one_to_none`; fixes prepared in `qa-artifacts/LT-GITMISC/next/` (not in the worktree) while the red build runs. Measurement scripts: `load.sh` (busy loops + parallel runs with `--report-time`, sampler `sample.sh` of fds / inotify instances every 200 ms), `spawns.sh` (strace of execve / clone per test), `hold_inotify.py` (holds this user's inotify instances down to N left).

## Failure cases
- (a) a failed lookup of a file's folder read as "keep the names" (a path through a link ends `OutsideRepo`, a final answer) -> test `crates/vr-git/tests/exec.rs::a_failed_lookup_of_a_file_folder_is_an_error_not_a_path_outside_the_repo` (direct `relative` + worker `LineChanges`)
- a failed lookup cached as a final answer -> same test: the worker's second `LineChanges` gets marks (errors never enter the worker cache, `worker.rs` inserts only `Ok`); vr-remote: each failed `OpenRoot` is followed by a new `OpenRoot` (no cache, no `CloseRoot`) in the (b) test
- (b) a server EIO (or EMFILE/ENFILE/ENOMEM/EAGAIN/ESTALE/no errno) on `OpenRoot` read as "cannot be resolved" -> test `crates/vr-remote/tests/git.rs::git::canonicalize_maps_a_passing_server_io_error_to_an_error_and_a_lasting_one_to_none`
- an answer kept as an answer: a missing folder keeps its names (`relative(gone/new.txt)` in the (a) test); ELOOP / ENAMETOOLONG stay `Ok(None)` (the (b) test; the existing `canonicalize_maps_a_failed_call_to_an_error_and_a_missing_path_to_none` keeps ELOOP)
- unbounded retry: no new retry loop; the new errors are `GitError::Io`, which vr-ide's `retryable` sends to the existing `RETRY_TRIES`-bounded path (discovery: `remote_git_a_folder_lookup_that_keeps_failing_is_tried_a_bounded_number_of_times`; marks / inline blame: `remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times`), run in the related `git_` set
- a test that only passes unloaded -> every vr-ide test run also once under load (`load.sh`), and blame_column_tests measured under load before any change
- step 4 (red, base 02838a8b + tests only; logs `red-a.log`, `red-b.log`): (a) FAILED `left: Err(OutsideRepo(".../work-link/a.txt")) right: Err(Io("not connected"))` - the failed lookup of the link folder became a final "outside the repo"; (b) FAILED `5 -> Ok(None)` - a server EIO on `OpenRoot` read as "cannot be resolved". Fixes copied in from `next/`.
- step 5 (measure, base binary `vr_ide-base` = 02838a8b, logs in qa-artifacts/LT-GITMISC/): numbers below.

### Measurement
Load "heavy" = LT-GIT's red condition: 40 busy loops on 8 CPUs + 3 parallel runs of `blame_column_tests remote_git git_`, 32 test threads each (`load.sh`); per-test times by libtest `--report-time`; inner waits by temporary `MEASURE` lines in a copy-built binary (`vr_ide-instr`, test file restored from `orig/`, cmp ok).

| # | Item | Run | Number | Reading |
|---|---|---|---|---|
| 1 | blame_column_tests, unloaded | `blame-unloaded.log` | 16/16 pass; slowest `a_busy_git_folder…` 2.35 s, rest <= 0.51 s | - |
| 2 | blame_column_tests, heavy (base) | `heavy1..3.log` | 3 x 16/16 pass; slowest whole tests 24.9 s (`a_slow_blame_of_another_tab…`), 24.7 s (`toggle_shows…`), 20.5 s, 19.2 s | the only reds of the 3 runs: `cleanup::cat::projects::tests::a_target_git_*` (not mine, known from LT-GIT) |
| 3 | `wait_column` (the `wait` on `git_tests::WAIT`), heavy | `meas1..3.log`, 27 waits | median 5.1 s, max 21.2 s (2 of 27 over 15 s) | the LT-GIT reds of `author_names_from_git_are_sanitized` were this wait on the old 15 s bound; on `WAIT` 60 s (LT-GIT) the max leaves 38.8 s |
| 4 | `a_busy_git_folder_never_keeps_a_slow_blame_from_showing` own fixed bound 12 s, heavy | `meas*.log` | 2.9 / 3.5 / 7.3 s to the column | 4.7 s margin at the heavy load; same liveness class as `wait` (LT-GIT saw it red once): FIX — bound on `WAIT` |
| 5 | `a_slow_blame_of_another_tab_never_holds_back_this_one` speed bound 20 s, heavy | `meas*.log` | 2.1 / 7.8 / 13.2 s | a speed oracle against the other tab's 30 s sleep; 6.8 s margin; widening it weakens the oracle: KEEP |
| 6 | EMFILE: fd limit | `ulimit -n`, `/proc/self/limits` | soft = hard = 1 048 576; test processes' fds summed max 1 381 (`meas-sample.log`, 27 samples) | the fd limit is not near |
| 7 | EMFILE: inotify instances (`fs.inotify.max_user_instances` = 128 per user) | `heavy-sample.log`, `meas-sample.log` | this user's instances at rest 38-40 (the user's other programs); during the heavy run max 119 of 128 (tests 61 of them, 3 processes) | the limit the LT-GIT EMFILE hit: `inotify_init1` answers EMFILE when the user's 128 instances are taken |
| 8 | EMFILE repro (`hold_inotify.py` holds the user's instances down to N left, runs the test) | `emfile-leave0/1/2/8.log` | left 0: `git: cannot watch .git (Too many open files (os error 24)); branch and marks refresh after edits only` = the LT-GIT message, test FAILED; left 1: FAILED; left 2 and 8: pass (0.33 s / 0.19 s) | reproduced deterministically; it is the shared per-user inotify limit, not a leak: after the runs the user is back at 38 instances |
| 9 | inotify per product window | code: `Watcher::new` call sites outside tests | 4 (app.rs file watcher, git.rs one `.git` watcher per GitState, vr-fs place.rs, vr-server hub per connection): each `Watcher` = 1 instance | a window costs a handful of the 128; the test count scales with test threads x processes, not with time (no growth) |
| 10 | git spawns per request (strace execve, `sp-*.strace`) | `status_bar_shows_branch…`, `marks_match…`, `blame_line_shows…` | discovery: `config` (driver list) + `rev-parse` = 2, + 1 `config` after the config files are known; Head: 2 (`symbolic-ref`, `rev-parse --verify`); AheadBehind: 4 = the same 2 as Head + `rev-parse @{upstream}` + `rev-list`; marks: 2 (`ls-files`, `cat-file`); inline blame: 2 (`ls-files`, `blame`) + `--version` once per runner | every `.git` change asks Head and AheadBehind together: 6 gits, 2 of them repeat Head's reads. Fix tried and REVERTED (step 7): it changes the oracle of `remote_git_tests.rs` (not in this row) -> proposed row |
| 11 | fork cost of the test binary (strace -T of clone without CLONE_VM in the parent) | light load (a build running): `sp-status_bar…`; heavy (40 loops): `sp-loaded` | light: median 0.34 ms, max 0.53 ms (n=47); heavy: median 0.33 ms, max 9.4 ms (n=46); time from one git exec to the next: light median 11.4 ms, heavy median 67.3 ms (max 387 ms) | fork is ~3 % (light) / ~0.5 % (heavy) of a git call; the binary's size on disk (debuginfo) is not mapped memory. The setsid `pre_exec` / fork path is not the cost: CLOSE (no spawn-path change; setsid stays for SEC-12) |

Decisions from the numbers:
- blame waits: (3) is already covered by LT-GIT's `WAIT`; (4) FIX: the busy-folder bound moves to `WAIT` (the writes continue until the column shows, so a product that kills the running blame on each ask still never shows: the oracle stays, proved by mutation below); (5) KEEP.
- EMFILE: CLOSE in code. Cause measured and reproduced: the per-user inotify instance limit (128) shared with the user's other programs (~40) and exceeded only by 3 parallel 32-thread test processes (max 119/128 seen); the product already reports it as the `git.cannot_watch` notice and falls back. No fd leak (fds max 1 381 of 1 048 576; instances back to rest after the runs). Load scripts of later tasks: at most 2 parallel 32-thread processes, or the user raises `fs.inotify.max_user_instances` (machine setting, the user's decision; not done).
- spawn cost: the fork path CLOSED (11); the repeated HEAD read in AheadBehind (10) is PROPOSED as its own row (see Out-of-scope), not changed here.
- step 6 (green build `vr_ide-fix`, `build1.log`): `cargo test -p vr-git` all ok (`green-vr-git.log`: 20 + 30 + 9 + 3 + 14 + 29 + 9 passed, 1 ignored as at HEAD); `cargo test -p vr-remote --test git` ok (`green-remote-git.log`). The ahead/behind spawn test was red first on the tree with only (a) applied (`red-ab.log`: runs `symbolic-ref, rev-parse, rev-parse, rev-list`), green after.
- step 7 (running at hand-off check): `git_` x3 unloaded, `blame_column_tests` unloaded, `git_ blame_column_tests` once under 8 busy loops (`load.sh … loaded 1 8 8`) -> logs `git1..3.log`, `blame.log`, `loaded1.log`.

- step 7 (related runs of `vr_ide-fix`): `blame_column_tests` 16/16 ok (2.23 s). `git_` x3 and once loaded (8 busy loops): each `61 passed; 1 failed` / `75 passed; 1 failed` — the 1 = `remote_git_tests::remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times` "timed out waiting for the last reads": its oracle counts `symbolic-ref` = 2 x tries because "HEAD and ahead/behind each run `symbolic-ref` first" (remote_git_tests.rs:935-942). My ahead/behind change (no HEAD read) removed AheadBehind's `symbolic-ref`, so the count never reaches 2 x tries. remote_git_tests.rs is not in this row's files, so the change is REVERTED (repo.rs `ahead_behind` back to 02838a8b; its vr-git test removed, kept as `qa-artifacts/LT-GITMISC/exec.rs.with-ab-test`). Loaded sampler: user inotify max 49, test fds max 185, no EMFILE.
- Proposed row (spawn count): `Repo::ahead_behind` drops its `head()` (2 of the 6 gits per `.git` change; detached -> `@{upstream}` exits 128, unborn -> `rev-list` exits 128, both still `None`); needs `remote_git_tests.rs` bounded test to count `symbolic-ref` = tries (Head only) and `@{upstream}` = tries (AheadBehind); test ready in `exec.rs.with-ab-test` (`ahead_behind_runs_two_gits_and_is_none_when_detached_or_unborn`, red on the old code: `red-ab.log`).

## State for a fresh developer (HANDOVER)
- Code in the worktree (uncommitted, rustfmt'ed): `crates/vr-git/src/repo.rs` ((a): `relative` / `canonical_lenient` return the lookup error; `ahead_behind` unchanged), `crates/vr-remote/src/git.rs` ((b): `unresolvable` keeps `RpcError::Io` as an answer only for ELOOP / ENAMETOOLONG), `crates/vr-ide/src/blame_column_tests.rs` (busy-folder bound on `git_tests::WAIT`, import of `WAIT`), tests `crates/vr-git/tests/exec.rs::a_failed_lookup_of_a_file_folder_is_an_error_not_a_path_outside_the_repo`, `crates/vr-remote/tests/git.rs::git::canonicalize_maps_a_passing_server_io_error_to_an_error_and_a_lasting_one_to_none`.
- Backups: originals at 02838a8b in `qa-artifacts/LT-GITMISC/orig/`; fixes in `next/` (`repo.rs` = current worktree file, `remote-git.rs`).
- NOT yet compiled after the revert (repo.rs `ahead_behind` + exec.rs test removal): `unverified: tree not compiled since step 7 revert`.
- Next steps, in order (env: `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/LT-GITMISC/target CARGO_PROFILE_DEV_DEBUG=0`, cargo through `$TEAM_BIN/run-heavy.sh`, each as a background task):
  1. `cargo test -p vr-git` and `cargo test -p vr-remote --test git` (expect all ok); `cargo test -p vr-ide --lib --no-run`, copy the binary (path in the build log, `target/debug/build/vr-ide/<hash>/out/vr_ide-<hash>`) to `qa-artifacts/LT-GITMISC/vr_ide-fix`.
  2. From `crates/vr-ide`: `vr_ide-fix git_` x3 and `vr_ide-fix blame_column_tests`; once loaded: `qa-artifacts/LT-GITMISC/load.sh <bin> loaded 1 8 8 git_ blame_column_tests` (expect 62/62 git_; the earlier 1 failure was the reverted change).
  3. `qa-artifacts/LT-GITMISC/mutate.sh` (M-busy: worker lane kills the same-file blame -> `a_busy_git_folder…` must fail "the column never appeared" within WAIT; M-lenient: `.ok().flatten()` back -> the (a) test must fail; the script restores each file from `fixed/` and prints the cmp result).
  4. `cargo clippy -p vr-git -p vr-ide -p vr-remote --all-targets -- -D warnings`; `cargo fmt --all -- --check`.
  5. `cmp qa-artifacts/LT-GITMISC/orig/cmd.rs crates/vr-git/src/cmd.rs`, `cmp orig/vr-ide-git.rs crates/vr-ide/src/git.rs` (both must be untouched); `git -C <worktree> diff --stat` = the 5 files above; remove `vr_ide-base`, `vr_ide-instr`, `vr_ide-fix` copies.
  6. Fill `## Evidence`, `## Summary` (files changed; out of scope: the proposed ahead/behind row; `Repo::is_parent_repo_of` also reads a failed root lookup as "compare as given" (label only; the root's canonical form is cached from discovery, so rare) -> same proposed row; `cleanup::cat::projects::tests::a_target_git_*` red under heavy load, not mine), `## Self-review`, `## Rule compliance` (BASE-1/3/6/14/16/19/24/25/38/51/54, COST-5/8/26/31, USER-20/21/22, n-a lines) and check with `$TEAM_BIN/rule-checks.sh notes-table`.
- Files outside the row's main list touched: `crates/vr-remote/src/git.rs` (allowed for (b)), `crates/vr-remote/tests/git.rs` (its test file, for (b)). Nothing under vr-server, ssh/, remote/, commands/, remote_explorer or remote_git_tests touched.
- Nothing left running (all my background tasks ended; busy loops stopped by pid in load.sh; hold_inotify.py ends with its child).
- step 8 (second developer, HANDOVER steps 1-6 done): tree compiled after the revert; all runs below green; clippy found one `unused_mut` in the new exec.rs test (`let mut ask` -> `let ask`), fixed, then clippy, fmt and the exec test rerun green. The "not compiled" state above no longer holds.

## Evidence
All logs in `qa-artifacts/LT-GITMISC/`; env `CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/LT-GITMISC/target CARGO_PROFILE_DEV_DEBUG=0`, cargo through `$TEAM_BIN/run-heavy.sh`.
- `cargo test -p vr-git` exit 0 (`final-vr-git.log`): `ok. 30 passed` / `ok. 0 passed; 1 ignored` (as at HEAD) / `ok. 8 passed` (exec) / `ok. 3 passed` / `ok. 14 passed` / `ok. 29 passed` / `ok. 9 passed` / doc `ok. 0 passed`; after the `mut` fix `cargo test -p vr-git --test exec`: `ok. 8 passed; 0 failed` (`final-exec.log`).
- `cargo test -p vr-remote --test git` exit 0 (`final-remote-git.log`): `ok. 20 passed; 0 failed`.
- `cargo test -p vr-ide --lib --no-run` exit 0 (`build2.log`), binary copied as `vr_ide-fix`; from `crates/vr-ide` (`final-git1..3.log`, `final-blame.log`):
  - `vr_ide-fix git_` x3: `ok. 62 passed; 0 failed; 1746 filtered out` (6.26 s / 5.65 s / 5.47 s)
  - `vr_ide-fix blame_column_tests`: `ok. 16 passed; 0 failed` (2.25 s)
  - loaded `load.sh vr_ide-fix final-loaded 1 8 8 git_ blame_column_tests` (8 busy loops, 8 test threads; a cargo build of the mutation ran at the same time): `ok. 76 passed; 0 failed` (10.46 s), `EMFILE lines: 0`, sampler max `user_inotify=51 tests_fd=221 tests_inotify=10`.
  - `cleanup::cat::projects::tests::a_target_git_*`: not in these filters, no failure seen in this round.
- Red proofs by mutation (`mutate.sh`, BASE-51; copies in `fixed/`, each restored and cmp-checked):
  - M-busy (worker kills the running blame of the same file on each ask): `FAILED. 0 passed; 1 failed ... finished in 60.29s` — `panicked at crates/vr-ide/src/blame_column_tests.rs:534:9: the column never appeared`; `M-busy: worker.rs restored (cmp ok)`.
  - M-lenient (`git.canonicalize(parent).ok().flatten()` back): `FAILED. 0 passed; 1 failed` — `left: Err(OutsideRepo(".../work-link/a.txt")) right: Err(Io("not connected"))`; `M-lenient: repo.rs restored (cmp ok)`.
  - (b) red on the base tree: `red-b.log` (`5 -> Ok(None)`), step 4.
- `cargo clippy -p vr-git -p vr-ide -p vr-remote --all-targets -- -D warnings`: exit 0 (`final-clippy.log`, after the `mut` fix; the first run exit 101 on `unused_mut` at exec.rs:361).
- `cargo fmt --all -- --check`: exit 0 (`final-fmt.log`).
- cmp: `orig/cmd.rs` = `crates/vr-git/src/cmd.rs` (untouched), `orig/vr-ide-git.rs` = `crates/vr-ide/src/git.rs` (untouched), `fixed/worker.rs` = `crates/vr-git/src/worker.rs`, `fixed/repo.rs` = `crates/vr-git/src/repo.rs`. `git diff --stat`: the 5 files, `125 insertions(+), 23 deletions(-)`.
- Copied binaries `vr_ide-base`, `vr_ide-instr`, `vr_ide-fix` removed.

## Summary
- (a) `Repo::relative` / `canonical_lenient` (`crates/vr-git/src/repo.rs`): a lookup of a file's folder that could not be made is the error (`GitError::Io` / `Timeout`), not "keep the names"; a missing folder still keeps its names. The worker never caches errors, so the next ask answers.
- (b) `unresolvable` (`crates/vr-remote/src/git.rs`): a server `RpcError::Io` on `OpenRoot` is "cannot be resolved" only for ELOOP / ENAMETOOLONG; EIO, EMFILE, ENFILE, ENOMEM, EAGAIN, ESTALE and no errno are errors, retried by vr-ide's existing bounded `RETRY_TRIES` path.
- blame waits: `a_busy_git_folder_never_keeps_a_slow_blame_from_showing` bound 12 s -> `git_tests::WAIT` (oracle kept, proved by M-busy); `wait_column` already on `WAIT` (LT-GIT); `a_slow_blame_of_another_tab…` 20 s speed bound KEPT (Measurement 5).
- EMFILE: CLOSED without code (per-user inotify instance limit 128 shared with the user's other programs; reproduced with `hold_inotify.py`; no fd leak). Load scripts of later tasks: at most 2 parallel 32-thread test processes.
- Spawn cost: fork path CLOSED (Measurement 11).
- Proposed row (out of scope): `Repo::ahead_behind` drops its `head()` read (2 of the 6 gits per `.git` change); needs `remote_git_tests.rs::remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times` to count `symbolic-ref` = tries and `@{upstream}` = tries; test ready in `qa-artifacts/LT-GITMISC/exec.rs.with-ab-test` (`ahead_behind_runs_two_gits_and_is_none_when_detached_or_unborn`, red on the old code: `red-ab.log`). Same row: `Repo::is_parent_repo_of` also reads a failed root lookup as "compare as given" (a label only; the root's canonical form is cached from discovery, so rare).
- Not mine: `cleanup::cat::projects::tests::a_target_git_*` red under the heavy (3 x 32-thread + 40 loops) base measurement runs (`heavy1..3.log`), known from LT-GIT; not seen in this round's runs.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| failing exec for a lookup | `crates/vr-git/tests/exec.rs` | reused `Recorder::failing` (LT-GITDISC) |
| retry of a failed lookup | vr-ide `retryable`, `RETRY_TRIES` | reused; no new retry loop |
| liveness bound for git tests | `crates/vr-ide/src/git_tests.rs` | reused `WAIT` |
| errno names | rustix (already a vr-remote dependency) | reused `rustix::io::Errno` |
| load run + sampler | LT-LIST / LT-GITDISC load script idea | `qa-artifacts/LT-GITMISC/load.sh`, `sample.sh` (task scratch, not product) |

## Self-review
- Lost update / wrong final answer: every failed folder lookup that fed a final `OutsideRepo` or "cannot be resolved" is now an error the existing bounded retry asks again; real answers (missing folder, ELOOP, ENAMETOOLONG, NotFound, Denied …) stay answers, so no retry for them.
- Retry storm: no new loop; errors go to the `RETRY_TRIES`-bounded path covered by `remote_git_a_folder_lookup_that_keeps_failing_is_tried_a_bounded_number_of_times` and `remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times` (both green in `git_` x3 + loaded).
- Cache: errors never enter the worker cache (`worker.rs` inserts only `Ok`), proved by the second `LineChanges` in the (a) test; vr-remote keeps no cache of failed `OpenRoot`.
- Oracle loosening: the busy-folder bound moves to `WAIT` only because the writes go on until the column shows (M-busy still red within `WAIT`); the speed oracle of the other-tab test is kept.
- LIFE: no new thread, timer or cached value in product code.
- Comments say what the code does; no task ids or history wording in code, tests or comments.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | 5 files of the row; cmd.rs and vr-ide git.rs cmp-equal to base; nothing under fs.rs, fs_cache.rs, explorer.rs, ssh/, supervisor.rs, remote.rs, error.rs, vr-ide ssh/, remote/, commands/, vr-term |
| BASE-3 | pass | `red-a.log`, `red-b.log` red for the right reason before the fix |
| BASE-6 | pass | comments say what the code does; no task ids or history wording |
| BASE-14 | pass | every cargo and test run as a background task; no polling |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes from the start, progress per step, HANDOVER kept |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | clippy -D warnings exit 0, fmt --check exit 0 |
| BASE-38 | pass | rustfmt only on the changed files; fmt --check clean |
| BASE-51 | pass | M-busy and M-lenient red, each restored from `fixed/` with cmp ok |
| BASE-54 | pass | logs, scripts, target and copies only in qa-artifacts/LT-GITMISC; copied binaries removed |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched commands in scripts; Edit tool for code |
| COST-26 | pass | related sets only: vr-git, vr-remote --test git, vr-ide git_ and blame_column_tests |
| COST-31 | pass | Failure cases each with a test or measurement |
n-a: USER-22 (nothing removed). USER-20 pass (cargo through run-heavy). USER-21 pass (test data `a.txt`, `work-link`, `gone/new.txt`, `/repo`; no private names).

## Quick pass 1
- `crates/vr-remote/src/git.rs` `unresolvable`: the `RpcError::Io` arm compares the server's errno with the Linux values (named consts 40 and 36, one-line comment that the server runs on Linux) instead of the client's native `Errno::LOOP` / `Errno::NAMETOOLONG`; the unused `rustix::io::Errno` import is removed.
- Test: `canonicalize_maps_a_passing_server_io_error_to_an_error_and_a_lasting_one_to_none` already feeds raw 40 and 36 and expects `Ok(None)`; no change needed.
- `cargo test -p vr-remote --test git` 20 passed; `--lib` 104 passed; `cargo fmt -p vr-remote --check` clean.
