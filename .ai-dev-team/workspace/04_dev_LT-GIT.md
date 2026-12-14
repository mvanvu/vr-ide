# LT-GIT remote_git / git_ tests red under load: discovery errors read as "no repo"
- Worktree: /home/rainy/DEV/vr-ide/.worktrees/lt-git (branch team/lt-git at 0ac123e6)
- Files changed: `crates/vr-ide/src/git.rs` (bounded retry of a git call that timed out or failed on i/o: discovery, HEAD, ahead/behind, marks, inline blame; `GitState.retry`, `RETRY_TRIES` 3, `RETRY_FIRST` 1 s doubling), `crates/vr-ide/src/git_tests.rs` (`WAIT` 60 s liveness bound for `wait` / `wait_blame`; retry delay 0 in `git_app_with`), `crates/vr-ide/src/remote_git_tests.rs` (`FailFirst` exec, `failing_place`, `tick_for`, 5 tests; `wait_watched` on `WAIT`; retry delay 0 in `window`).
- Tests added (remote_git_tests.rs): `remote_git_a_discovery_that_times_out_is_looked_for_again`, `remote_git_a_branch_read_that_times_out_is_asked_again`, `remote_git_a_marks_read_that_fails_on_io_is_asked_again`, `remote_git_an_inline_blame_read_that_times_out_is_asked_again`, `remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times`. A fake exec fails the first runs holding a marker argument with `Timeout` / `Io`, so the failure is deterministic, not load-dependent.
- Commands run + result (trimmed output): see `## Evidence`.
- Deviations from the plan (with reason): the board's hypothesis (discovery errors -> "no repo") was one of two causes; the same lost update existed for HEAD / ahead-behind / marks / inline blame (seen: `git symbolic-ref timed out`) and is fixed the same way. The bigger share of the reds was slowness with no error at all (redc: every red), fixed as a test bound with the measured reason (`WAIT`).
- Out-of-scope issues noticed:
  - `not mine: crates/vr-ide/src/cleanup/cat/projects_tests.rs — a_target_git_calls_ignored_but_that_holds_tracked_files_is_blocked` (and two siblings `a_target_git_does_not_ignore…`, `a_target_with_a_git_tracked_file…`) red under the heavy load in redb/redc before any change and in green3; the single test passes alone (`1 passed`). Matched only because the filter `git_` hits them.
  - `blame_column_tests::a_busy_git_folder_never_keeps_a_slow_blame_from_showing` and `author_names_from_git_are_sanitized` (blame_column_tests.rs, not in my files) red once under the heavy load: same slowness class, their own 15 s waits.
  - `remote_git_watch_held_through_a_replaced_folder_moves_to_its_parent` red once in redc with `Too many open files (os error 24)` (3 test processes x 32 threads); not seen in any other run.
  - vr-git `discover_with` answers `Ok(None)` when the server probe / canonicalize call fails (vr-remote maps a failed call to "missing"), so that case is still "no repo" until a change; fixing it needs vr-git / vr-remote (other crates) — proposed row.
  - Cause of the slowness: each git call forks the ~480 MB, many-threaded test binary (setsid needs `pre_exec`, so no posix_spawn); under load a single read took 5.8–16 s. A vr-git change (spawn path) could be measured in its own row.

## Progress
- step 1: read the board row, LOAD-TIME notes (LT-GIT split row), git.rs discovery / drain paths, remote_git_tests.rs, vr-remote git exec.
- step 2: measurement build: temporary `eprintln!("LTGIT ...")` in `spawn_discovery` (discover result + time) and `drain_responses` (read errors); git.rs copied first to `qa-artifacts/LT-GIT/git.rs.orig` (BASE-51). Test binary copied to `qa-artifacts/LT-GIT/vr_ide-instr`. Load: `qa-artifacts/LT-GIT/red.sh` = `burn.sh` (16 busy loops, self-ending after 300 s, 8 CPUs) + 3 parallel runs of `vr_ide-instr remote_git git_`.

### Candidate lost-update paths read in the code (before measuring)
1. discovery `Err(Timeout | Io | Failed ..)` -> `RootState::NoRepo`, never looked at again until a `.git` event (git.rs `spawn_discovery`).
2. `Pending::Head` / `Pending::AheadBehind` error -> `head`/`ahead` = None, asked again only on a `.git` event.
3. `Pending::Marks` error -> marks removed, `asked_marks` keeps `(serial, version)`: asked again only on the next edit.
4. `Pending::Blame` (inline) error -> `BlameSet{blame: None}`, `asked_blame` kept: asked again only on the next edit.
5. vr-git `discover_with` returns `Ok(None)` when the server probe / canonicalize call fails (vr-remote maps those failures to "missing"): out of this task's files.

### Measurement (instrumented binary, logs in qa-artifacts/LT-GIT/)
| Run | Load | Result | git errors seen (LTGIT lines) | slowest single answer (request -> answer) |
|---|---|---|---|---|
| red1..3 | 16 busy loops + 3 parallel runs (8 test threads each) | 3x `52 passed; 0 failed` (18 s) | (captured, not shown) | - |
| redb1..3 | 40 busy loops + 3 parallel runs (32 threads, --nocapture) | 45/52, 32/52, 47/52 passed: remote_git gutter_and_blame (3), hostile_blame (2), branch_and_ahead_behind (1), git_scopes_to_active_place (1) + 17 local git_tests, all `git_tests.rs:175 timed out waiting for …` | discovery `git rev-parse timed out` x2 (took 10.4 s, 13.2 s -> root left "no repo" for good); read `git symbolic-ref timed out` x1 (Head -> branch gone until a `.git` event); the rest are expected by their tests (GitNotFound of the NoGit fakes, `not connected` of the relink tests, `git config failed (-1)` = the hung / gated shim gits killed at shutdown by a_hung_discovery… and git_never_runs…) | - |
| redc1..3 | same as redb + per-request timing | 39/52, 39/52, 40/52 passed (same names) | none this time | 16.3 s (inline blame), 15.2 s (marks), 14.1 s (ahead/behind); 355 answers; the failing tests' answers were still on their way (e.g. remote gutter_and_blame: Head answered after 11.9 s, marks and blame never within the 15 s wait) |
| gate1 | full lib (32 threads) + 1 run of the git modules (32 threads) | git modules `52 passed` (9.7 s); full lib: 5 failures outside git (place_audit = my temporary eprintln lines, docs_table = no CARGO_MANIFEST_DIR outside cargo, remote_explorer root (LT-ROOT), sec_) | none | 5.8 s |

- step 3: measurement lines removed by `cp qa-artifacts/LT-GIT/git.rs.orig` back (cmp clean) before the fix.
- step 4: fix + tests written (git.rs retry of discovery / HEAD / ahead-behind / marks / inline blame; git_tests.rs `WAIT` 60 s and retry delay 0 in the helpers; remote_git_tests.rs `FailFirst` exec + 5 tests). First build: 4 of the new tests green (inline blame one not matched by the filter); a deprecation warning (`fetch_update`) fixed with `try_update`.

Conclusion (two causes, both real):
- A. Lost update (product, the board's hypothesis, now SEEN): a git call that times out under load (`Timeout`) or fails on i/o leaves the root "no repo" (discovery) or the branch / ahead-behind / marks / inline blame empty, with nothing asking again until an unrelated change. Seen 3 times in 3 heavy runs. Fix: code retries such a read, bounded.
- B. Slowness (test bound): with no error at all, a single git answer took up to 16.3 s under the heavy load (5.8 s under the gate-like load), and a test waits for a chain of up to ~5 answers queued on one repo worker (discovery, HEAD, ahead/behind, marks, blame) inside one 15 s `wait`. Every red of redc is of this kind. The 15 s wait is a liveness bound ("it arrives"), not a speed oracle; the speed oracles of these modules (debounce / rest tests, `git_never_runs_on_the_ui_thread`, the hung-git kill bound of 2 s) are not touched.

## Failure cases
- lost update, discovery: a discovery git that times out is looked for again -> test `remote_git_tests.rs::remote_git_a_discovery_that_times_out_is_looked_for_again`
- lost update, branch / ahead-behind read that times out -> test `remote_git_tests.rs::remote_git_a_branch_read_that_times_out_is_asked_again`
- lost update, marks read that fails on i/o -> test `remote_git_tests.rs::remote_git_a_marks_read_that_fails_on_io_is_asked_again`
- lost update, inline blame read that times out -> test `remote_git_tests.rs::remote_git_an_inline_blame_read_that_times_out_is_asked_again`
- a git that keeps failing is not hammered (retries bounded: discovery, HEAD / ahead-behind, marks, inline blame; each asked exactly 1 + RETRY_TRIES times with its file shown) -> test `remote_git_tests.rs::remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times` (round 1: marks `ls-files`/`Io` and inline blame `blame`/`Timeout` added)
- unbounded retry when a marks / inline blame try comes due while its tab is hidden (the record was dropped and the count started over on every tab switch) -> test `remote_git_tests.rs::remote_git_a_read_due_while_its_tab_is_hidden_keeps_its_tries` (round 1; red on the round base and on the reviewer's swap mutant, green on the fix and on the fix with the swap)
- timing bounds under load on 8 threads -> the liveness waits of the git modules (`git_tests::wait`, `wait_blame`, `remote_git_tests::wait_watched`) from 15 s to `git_tests::WAIT` 60 s, with the measured reason above; speed oracles untouched
- git child processes slow under load -> measured (table above): no product time limit changed (vr-git's 10 s per call stays); a call that passes it is now retried (cases above)
- the input changing while a retry waits (root removed, file edited, `.git` changed, place gone): structural, no separate test. A discovery try lives on `RootGit` (goes with the root; a `.git` event clears `tries` and `retry_at` on both event paths, round 1). A Head / ahead-behind try is pruned with its repo serial and on a `.git` change. A marks / inline blame try is pruned when a newer text or another key is asked for its path, when its repo goes, and by `forget_repo` / `forget_doc` / `forget_path` (`drop_text_retries`, round 1). The existing root-removal / place-removal tests run in the related set but do not hold a retry pending.
- shutdown / exit while a retry waits: shutdown drops roots and repos; `closed` stops a discovery thread -> existing `removing_a_root_and_exit_shut_the_git_workers_down`, `a_hung_discovery_git_is_killed_at_exit` in the related run
- n-a: ownership / auth / input size (no new entry path; reads only, same exec and limits)

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| retry of a failed git read | capabilities.md (vr-git, git.rs rows; `grep -n -i "retry\|backoff"`), `grep -n retry crates/vr-ide/src/git.rs` | none fits: `vr-remote` `Supervisor` `BACKOFF` / `MAX_TRIES` is a thread + `Clock` driven link reconnect, not a per-key retry driven by the UI tick; FU-RLOCK `with_lock` backoff is a lock wait. Built in git.rs (`retry_later` / `retry_due`, private to git.rs, so no capabilities.md line) |

## Status (checkpoint)
- Root cause: FOUND and measured (two parts, table above). A: a `Timeout` / `Io` git failure was taken as the answer (lost update) — fixed in git.rs with a bounded retry decided by code. B: no error, git answers slower than the 15 s liveness wait under load — `git_tests::WAIT` 60 s with the measured reason.
- Done: fix in git.rs; 5 new tests in remote_git_tests.rs; WAIT + retry 0 in the test helpers. Build 3 green on 4 of 5 new tests.
- Left: nothing; all steps done (see `## Evidence`).
- step 5: build 4 -> related run green; red proof by mutation; 3 loaded green runs; check; guard; scratch binaries removed (logs kept in qa-artifacts/LT-GIT/).

## Evidence
```
# related, unloaded (vr_ide test binary of build 4: `remote_git git_`)
test result: ok. 57 passed; 0 failed; 0 ignored; 0 measured; 1801 filtered out; finished in 4.87s

# red proof: git.rs copied to qa-artifacts/LT-GIT/git.rs.fixed, `retryable` mutated to `false`,
# built (build-mut.log), copied back, `cmp` ok ("restored-cmp-ok"); mutant run of the 5 new tests:
test remote_git_tests::remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times ... FAILED   (timed out waiting for the last discovery)
test remote_git_tests::remote_git_a_discovery_that_times_out_is_looked_for_again ... FAILED                   (timed out waiting for branch)
test remote_git_tests::remote_git_a_branch_read_that_times_out_is_asked_again ... FAILED                      (timed out waiting for branch)
test remote_git_tests::remote_git_an_inline_blame_read_that_times_out_is_asked_again ... FAILED               (timed out waiting for inline blame)
test remote_git_tests::remote_git_a_marks_read_that_fails_on_io_is_asked_again ... FAILED                     (timed out waiting for gutter marks)
test result: FAILED. 0 passed; 5 failed; ... finished in 60.06s

# green under the same heavy load that was red before (red.sh: 40 busy loops + 3 parallel runs, 32 threads each, 8 CPUs)
green1: test result: ok. 57 passed; 0 failed (40.74s)
green2: test result: ok. 57 passed; 0 failed (40.26s)
green3: test result: FAILED. 56 passed; 1 failed (39.09s) -- the 1 = cleanup::cat::projects::tests::a_target_git_calls_ignored_but_that_holds_tracked_files_is_blocked (not mine, see above; alone: 1 passed)
# before the change, same load: redb 45/32/47 of 52 passed, redc 39/39/40 of 52 passed (all git/remote_git reds = timed out waiting)

# cargo check --workspace --all-targets (run-heavy): Finished `dev` profile ... exit 0
# guard (run-heavy, as written): cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 20.30s   guard-exit=0
# after the guard only comment text changed (task ids removed from two comments); rustfmt --edition 2024 --check on the 3 files: clean
```

## Readers
- `RootGit.tries/retry_at`, `GitState.retries`: read only in git.rs (`drain_discovered`, `drain_responses`, `retry_due`, `root_git_changed`, `drain_git_events`, `shutdown`). `GitState.retry`: git.rs (`settings_of` copies it to an SSH place's git), test helpers. No UI reader changed: a read waiting for its retry shows what a failed read showed before (no branch / no marks / no inline blame).

## Self-review
- Bounded: at most 3 retries per discovery / read key (1 s, 2 s, 4 s); tries restart only on a new input (a root's `.git` event, a `.git` change of the repo, a new text version), so a git that keeps timing out costs 4 calls per input, never a loop (test `…_tried_a_bounded_number_of_times`).
- Retryable = `Timeout` | `Io` only. `Failed` (git exits non-zero), `Refused`, `TooLarge`, `Parse`, `GitNotFound`, `Superseded`, `ShutDown` are answers and keep the old behaviour (the no-git notice, the hung-git shutdown tests stay green).
- Stale retries are dropped: a root removed (record lives on `RootGit`), a repo gone (Head/AB pruned by serial), a newer text (marks/blame keyed by version, pruned when no longer the asked key), shutdown clears all.
- Marks / blame retries work by dropping the "asked" mark, so `schedule` asks again with its own rules (only the shown file, debounce); a file not shown when the retry is due is asked when it is shown again.
- The blame column (`FileBlame`) is untouched: it already reports its failure as a notice and is asked again by the user.
- `WAIT` 60 s: a liveness bound only. Speed oracles (`edits_are_debounced…`, `a_hung_discovery_git_is_killed_at_exit` 2 s, `git_never_runs_on_the_ui_thread`) unchanged. A test that really hangs now fails after 60 s instead of 15 s.
- BASE-42: `WAIT` and the retry delay are compiled into the tests; the same on the local machine and on CI (`.github/workflows/test.yml` `runs-on: ubuntu-24.04`, `cargo test --workspace --locked`, default test threads); no parallelism or resource setting changed. Done only after the CI run of the merge passes (D-CI-4: master CI is the gate).

## Commit message (proposed)
Retry git reads that time out or fail on i/o, and wait longer for git answers in the tests

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat 0ac123e6`: only crates/vr-ide/src/git.rs, git_tests.rs, remote_git_tests.rs (the row's files); round 1 `git diff 4e6be883 --stat`: only git.rs, remote_git_tests.rs |
| BASE-2 | pass | no public contract changed; `GitState` gains `pub retry` (crate-internal use), private retry state |
| BASE-3 | pass | 5 new tests seen red on the mutant (`retryable` -> false), `## Evidence` red proof; reds reproduced under load first (redb/redc); round 1: `remote_git_a_read_due_while_its_tab_is_hidden_keeps_its_tries` red on the round base (12 runs vs 4) and on the swap mutant of it (12 vs 4), green on the fix and on the fix with the swap |
| BASE-4 | pass | `## Evidence` (related, red proof, loaded green, check, guard) |
| BASE-5 | pass | every cargo command through `$TEAM_BIN/run-heavy.sh` (build1..4, build-mut, check, guard); test binaries run directly from copies; burners self-ending (`timeout 300`), `pgrep` empty at the end |
| BASE-6 | pass | comments describe what the code does; task ids removed from two new comments (`grep -n LT-GIT crates/vr-ide/src/*.rs` empty) |
| BASE-14 | pass | long builds / runs as background tasks, turn ended while waiting, no polling loop |
| BASE-16 | pass | `## Reuse`: no retry helper existed in git.rs / vr-git; tests reuse `go_remote`, `window`, `open_in_place`, `wait_place_marks`, `Fixture`; `## Reuse` row filled (Supervisor BACKOFF and the FU-RLOCK lock backoff do not fit) |
| BASE-19 | pass | notes created before the first change; `## Progress` steps 1-5 |
| BASE-25 | pass | guard as written, `guard-exit=0` (`qa-artifacts/LT-GIT/guard.log`) |
| BASE-32 | pass | D-CI-4 (master CI is the gate) and D-NOAI-12 (LT-GIT opened after LOAD-TIME) kept; nothing pushed |
| BASE-38 | pass | `rustfmt --edition 2024` only on the 3 changed files; round 1: `rustfmt --edition 2024` on git.rs and remote_git_tests.rs only |
| BASE-42 | pass | `## Self-review` BASE-42 line (same value on every runner, no parallelism change) |
| BASE-47 | pass | `## Readers` |
| BASE-51 | pass | git.rs copied to `qa-artifacts/LT-GIT/git.rs.orig` before the measurement lines and to `git.rs.fixed` before the mutation; both undone by `cp` back + `cmp` (`restored`, `restored-cmp-ok`, final `git.rs-unchanged-since-fix`); round 1: git.rs copied to `git.rs.r1-fixed` before the three mutant builds (`git.rs.mut-swap-base`, `git.rs.mut-swap-fixed`, `git.rs.r1-base`), restored by `cp` + `cmp` (`restored-cmp-ok` twice) |
| BASE-54 | pass | builds in the shared CARGO_TARGET_DIR; logs / scripts in `qa-artifacts/LT-GIT/`; the 3 copied test binaries removed; round 1: CARGO_TARGET_DIR `qa-artifacts/LT-GIT/target` as the brief says, logs `qa-artifacts/LT-GIT/r1-*` |
| BASE-56 | pass | one retry rule (Timeout/Io, 3 tries, doubling) for the reads the lost update hit; no option, setting or notice added beyond the test seam `retry` (as `debounce` / `rest`) |
| COST-1 | pass | heavy commands via run-heavy |
| COST-3 | pass | no polling: background tasks with completion notices |
| COST-5 | pass | burners `timeout`-bounded; nothing left running (`pgrep` empty) |
| COST-7 | pass | measured with in-binary eprintln lines and grep over logs |
| COST-8 | pass | batched edits (perl multi-substitution, one Edit per block), batched reads |
| COST-9 | pass | nothing left running |
| COST-10 | pass | related set `remote_git git_` (57 tests incl. the 5 new) |
| COST-16 | pass | trimmed outputs in `## Evidence`; full logs in qa-artifacts |
| COST-23 | pass | loaded runs bounded (`timeout 600` per run, 300 s burners), results summarised per run |
| COST-25 | pass | load generator `burn.sh` bounded by `timeout 300` per loop |
| COST-26 | pass | related tests only; the full lib ran once only as load (gate1), allowed by the brief |
| COST-31 | pass | `## Failure cases` written before the code; `## Self-review`; round 1: marks and inline blame bound tested, hidden-tab case added, input-change case corrected to structural |
| COST-36 | pass | at most 3 parallel runs of the related modules (brief's allowance) |
| COST-37 | pass | shared CARGO_TARGET_DIR |
| COST-38 | pass | one queued compile check per build step through run-heavy; extra related / red-proof / loaded runs allowed by the brief for load tasks |
| COST-39 | pass | no process leaked (pgrep empty; burners and test runs ended) |

n-a: BASE-7, BASE-24 (no commit, no index change; the leader commits) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-9, BASE-23, BASE-43 (no entry path, auth or input boundary; read-only git through the same exec and limits) · BASE-10 (merged into COST-26) · BASE-11, BASE-13 (no stash/checkout/reset; no untracked file deleted outside my qa-artifacts folder) · BASE-12, BASE-28, BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-41, BASE-48, BASE-49 (no other repository, system, browser, container, credential or real machine state) · BASE-15 (no process of others stopped) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-21 (no secrets in output) · BASE-22 (new names follow git.rs: `retry` as `debounce`/`rest`, `RETRY_*` as `DEBOUNCE`/`REST`) · BASE-26 (no rewrite) · BASE-27 (no shared database) · BASE-34 (no step was blocked) · BASE-35 (no repeated user complaint in this task) · BASE-36 (no app scope change) · BASE-37 (defect found by tests, reproduced under load and by the deterministic tests, not on a running app) · BASE-39 (no schema) · BASE-44 (no client flow on a fake adapter) · BASE-45 (no AC named) · BASE-46 (no runtime walk; evidence is test output on this tree) · BASE-50 (developer, not a verifier) · BASE-52 (leader rule) · BASE-53 (no stored value with expiry) · BASE-55 (no screen) · COST-2 (developer role only) · COST-4, COST-29 (no full suite / sign-off) · COST-6 (no audit) · COST-11 (no e2e) · COST-12 (no outward requests) · COST-13 (scripts in qa-artifacts/LT-GIT) · COST-14 (no CI wait in this task) · COST-15, COST-17 (no goldens or generated images) · COST-18 (no doomed full run) · COST-19, COST-20 (one check set; no re-check round) · COST-21 (measured, as the brief asks) · COST-22 (no worktree target dir) · COST-24 (warm shared cache) · COST-27 (leader merges) · COST-28 (no flake quarantined) · COST-30 (reviewer rule) · COST-32 (no QC environment) · COST-33 (no checkpoint commit) · COST-34, COST-35 (leader rules) · COST-40 (run cost: leader's board) · LIFE-1, LIFE-2, LIFE-3, LIFE-4, LIFE-5, LIFE-6, LIFE-7, LIFE-8, LIFE-9, LIFE-10, LIFE-11 (no CRUD entity, trash view, API, bulk endpoint or database; read-only git calls, nothing deleted or overwritten)

# Fix round 1 (review_LT-GIT.md)
## Progress (round 1)
- r1 step 1: read review, git.rs retry_due / schedule / forget_*, tests. Traced the reviewer's swap mutant: with `schedule` before `retry_due`, the released mark is asked again at the start of the next tick, before `retain`, so the count still holds while the file stays shown; the hole is a release while the file is NOT shown (another tab active, or `schedule` not asking that tick): `retain` then drops the record and the next ask starts at tries=1 again (unbounded across tab switches). Round-base copies in `qa-artifacts/LT-GIT/*.r1-base`.
- r1 step 2: fix in git.rs (`retain` keeps a released marks / blame try while nothing is asked for its path and its repo lives; `drop_text_retries` in `forget_repo` / `forget_doc` / `forget_path`; unborn `.git` path clears `retry_at`). Tests in remote_git_tests.rs. First run: the bounded test counted 8 `ls-files` runs: correct, vr-git's inline blame also runs `ls-files` first (`crates/vr-git/src/blame.rs:103`); inline blame is now on only for the `blame` case.
- r1 step 3: red proofs (three mutant builds), restore + cmp, check, `git_` 3x, fmt, clippy (first clippy red: `type_complexity` on the read table; factored into `type MakeErr` + `const TEXT_READS`, then all rerun green).

## Round 1 replies
- [major] remote_git_tests.rs:912 marks / inline blame bound: **fixed**. (a) Added marks (`ls-files`, `usize::MAX`, `Io`) and inline blame (`blame`, `usize::MAX`, `Timeout`) to `remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times`, asserting `seen == 1 + RETRY_TRIES` after a 500 ms `tick_for` with the file shown, and nothing shown. (b) Made the bound independent of tick order and of the file being shown: `retry_due`'s `retain` keeps a released marks / blame try while no asked mark exists for its path (and its repo lives), so the next ask, whenever `schedule` makes it, finds the count; a new text / other key asked for the path, the repo going, and `forget_repo` / `forget_doc` / `forget_path` drop it. (c) New test `remote_git_a_read_due_while_its_tab_is_hidden_keeps_its_tries`. On the red proof: the swap mutant alone does NOT break the bound while the file stays shown (traced and run: with `schedule` first, the released mark is asked again at the start of the next tick, before `retain`, so the bounded test is green on it, 4 runs). The real hole is a try that comes due while the file is hidden (another tab active): `retain` dropped the record, and every tab switch started the count over. The new test is red on the round base (12 runs vs 4) and on the round base with the swap (12 vs 4); green on the fix and on the fix with the swap (order independence shown).
- [minor] git.rs:1549 unborn `.git` path: **fixed**, `retry_at = None` beside `tries = 0` (as `root_git_changed`).
- [minor] notes: **fixed**. Input-change case rewritten as structural (where each try record lives and what prunes it), with the round-1 pruning; `## Reuse` row filled.

## New states (round 1)
A marks / inline blame try "released" (asked mark dropped, waiting for `schedule` to ask again):
- quit / folder removal / place gone: `shutdown` clears `retries`; a removed repo fails `live(serial)` in `retain`.
- cancel / Esc: no user action cancels a git read; n-a.
- an error halfway: a failure of the re-ask increments the same record (`retry_later`), up to RETRY_TRIES; then `due` None with the asked mark set, so nothing asks again -> bounded test.
- the input changing: a new text version or another file's inline blame asked -> asked mark differs -> pruned, new key starts fresh; file closed / reopened (`forget_doc`, versions restart at 0), file changed on disk (`forget_path`), `.git` change (`forget_repo`) -> `drop_text_retries`; structural, see Failure cases.
- a second request: the same key asked again finds the record (the count holds) -> hidden-tab test.
- a concurrent writer: single-threaded state on the UI tick; the worker only answers; n-a.
- a call that never returns: vr-git's per-call time limit ends it as `Timeout`, which is the retried case; the record waits with `due` None (no extra asks while in flight).

## Evidence (round 1)
```
# red proof (qa-artifacts/LT-GIT/r1-redproof-*.log), test binary filter `remote_git_a_`
round base (git.rs at 4e6be883) + new tests:
  test remote_git_tests::remote_git_a_read_due_while_its_tab_is_hidden_keeps_its_tries ... FAILED   left: 12  right: 4
  test result: FAILED. 4 passed; 1 failed
round base with retry_due/schedule swapped:
  test remote_git_tests::remote_git_a_read_due_while_its_tab_is_hidden_keeps_its_tries ... FAILED   left: 12  right: 4
  test remote_git_tests::remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times ... ok
  test result: FAILED. 4 passed; 1 failed
fix with retry_due/schedule swapped:
  test result: ok. 5 passed; 0 failed
restored-cmp-ok   (git.rs == qa-artifacts/LT-GIT/git.rs.r1-fixed)
(red proofs ran before the clippy refactor of the test table into `TEXT_READS`; that refactor changes no behaviour)

# final tree, CARGO_TARGET_DIR=qa-artifacts/LT-GIT/target, all through run-heavy except fmt
cargo fmt --all -- --check                                   fmt=0
cargo clippy --workspace --all-targets -- -D warnings        clippy=0   Finished `dev` profile ... in 21.13s
cargo check --workspace --all-targets                        check=0    Finished `dev` profile ... in 4.42s
cargo test -p vr-ide --lib git_  run 1: test result: ok. 58 passed; 0 failed; ... finished in 6.28s
cargo test -p vr-ide --lib git_  run 2: test result: ok. 58 passed; 0 failed; ... finished in 6.04s
cargo test -p vr-ide --lib git_  run 3: test result: ok. 58 passed; 0 failed; ... finished in 6.07s
  (incl. the 5 earlier retry tests + remote_git_a_read_due_while_its_tab_is_hidden_keeps_its_tries)
git diff 4e6be883 --stat: crates/vr-ide/src/git.rs 36 +++--, crates/vr-ide/src/remote_git_tests.rs 82 ++++-
```
WAIT 15 -> 60 s changes untouched. Nothing left running of mine (the `cargo` processes seen in `pgrep` belong to the RM-VRIDE and LT-ROOT worktrees). `qa-artifacts/LT-GIT/target` kept for the reviewer / qc.

## Self-review (round 1)
- The bound no longer depends on `retry_due` running before `schedule`, nor on the file being shown at release; proven both ways (swap on the fix stays green).
- A released record cannot outlive what it was for: path re-asked with another key, repo gone, `forget_*`, shutdown.
- A released record never blocks a read: `schedule` decides the ask by the asked mark only; the record only carries the count.
- `drop_text_retries` keeps Head / ahead-behind tries (they have their own pruning on a `.git` change).
DONE LT-GIT
