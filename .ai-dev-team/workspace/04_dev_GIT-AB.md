# GIT-AB fewer git runs on a .git change; is_parent_repo_of without a second root lookup
- Worktree: .worktrees/git-ab (branch team/git-ab, base ec30583)
- Files changed: (see ## Files changed)
- Tests added: (see ## Failure cases)
- Commands run + result: (see ## Evidence)
- Deviations from the plan (with reason): see ## Deviations
- Out-of-scope issues noticed: see ## Out of scope

## Progress
- step 1: read repo.rs, worker.rs, vr-ide git.rs caller (discovery thread :1075-1086, Head + AheadBehind requests :1300, :1613, :1819), review_LT-GITMISC.md item 25-26, 04_dev_LT-GITMISC.md measurement 10.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| canonical start folder for the parent-repo label | repo.rs `discover_with` | reused: discovery already computes `start` (canonical through the exec); kept in `Repo` |
| HEAD state check for ahead/behind | repo.rs `head()` | not repeated: git's own `@{upstream}` / `rev-list` exit 128 says detached / unborn |
| git-run counter for tests | tests/exec.rs `Recorder` | reused (`runs`, `fail` on `canon`) |

## Failure cases
- detached HEAD: test crates/vr-git/tests/exec.rs::ahead_behind_runs_two_gits_and_is_none_when_detached_unborn_or_without_upstream (+ existing read.rs::head_branch_and_detached)
- unborn branch (with an upstream configured, and without): same exec.rs test (+ existing read.rs::unborn_repo_head_and_inline_blame)
- no upstream / upstream ref missing: same exec.rs test
- remote (vr-remote) places using the same API: crates/vr-ide/src/remote_git_tests.rs::remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times (counts per read through the server exec) + remote_git_branch_and_ahead_behind_come_from_the_server_and_follow_its_git_folder (unchanged, must stay green)
- is_parent_repo_of with a failed root lookup: test crates/vr-git/tests/exec.rs::the_parent_repo_label_needs_no_lookup_after_discovery
- Server/API ownership, auth fail-closed, input size limits: n-a: no API, no auth, no new input; time limits unchanged (every git run keeps the runner's limits)
- Files and shared data: n-a: read-only git calls, nothing written
- step 2 (red, `qa-artifacts/GIT-AB/red.log`): both new tests FAILED on the base code for the right reason: `ahead_behind_runs_two...` "on a branch: [symbolic-ref -q HEAD, rev-parse --verify -q HEAD^{commit}, rev-parse --abbrev-ref --symbolic-full-name @{upstream}, rev-list ...]" (4 runs, HEAD's 2 repeated); `the_parent_repo_label...` "assertion failed: sub.is_parent_repo_of(&fake.join("subdir"))" (failed root lookup compared as given).
- step 3 (green code): `Repo` keeps `start` (canonical discovery start, already resolved by discovery); `is_parent_repo_of(root)` -> `is_parent_repo()` = `start != workdir` (no lookup, no "compare as given"); `ahead_behind` no longer calls `head()`. Caller crates/vr-ide/src/git.rs:1082 updated; tests read.rs::parent_repo_is_reported and exec.rs::discover_resolve_and_stamps_go_through_the_exec moved to the new API (the latter now also discovers from a folder below the top through the exec); remote_git_tests.rs bounded test counts `symbolic-ref` = tries (HEAD) and `@{upstream}` = tries (ahead/behind). capabilities.md line updated.
- step 4: `cargo test -p vr-git` all ok (`green-vr-git.log`): lib 30, exec 10, place 3, read 14, security 29, worker 9 passed; bench 1 ignored (as at base).
- step 5: `cargo test -p vr-ide --lib -- git_tests remote_git_tests` 55 passed / 0 failed (`green-vr-ide.log`); guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0, 0 warnings (`guard.log`).
- step 6 (mutation, BASE-51): backup `qa-artifacts/GIT-AB/backup/repo.rs.final`; inserted `self.head()?;` at the top of `ahead_behind`; `exec::ahead_behind_runs_two...` FAILED ("on a branch: [symbolic-ref -q HEAD, rev-parse --verify -q HEAD^{commit}, ...]", `mut-head.log`); `remote_git_tests::remote_git_a_git_that_keeps_timing_out_is_tried_a_bounded_number_of_times` FAILED ("assertion left == right failed: symbolic-ref, left: 8" = 2 x tries, `mut-head-remote.log`); restored with `cp`, `cmp` ok.

## Evidence
```
cargo test -p vr-git  (green-vr-git.log)
  unittests src/lib.rs   ok. 30 passed; 0 failed
  tests/bench.rs         ok. 0 passed; 0 failed; 1 ignored
  tests/exec.rs          ok. 10 passed; 0 failed
  tests/place.rs         ok. 3 passed; 0 failed
  tests/read.rs          ok. 14 passed; 0 failed
  tests/security.rs      ok. 29 passed; 0 failed
  tests/worker.rs        ok. 9 passed; 0 failed
cargo test -p vr-ide --lib -- git_tests remote_git_tests  (green-vr-ide.log)
  test result: ok. 55 passed; 0 failed; 0 ignored; 2096 filtered out; finished in 7.22s
guard: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings  (guard.log)
  Finished `dev` profile ... in 1m 22s; exit 0; 0 warning/error lines
red (base code, red.log): both new exec.rs tests FAILED (see step 2)
```
All runs: CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/GIT-AB/target, through run-heavy.sh, as background tasks.

## Files changed
- crates/vr-git/src/repo.rs — `Repo.start` (canonical discovery start); `is_parent_repo_of(root)` replaced by `is_parent_repo()` (no lookup); `ahead_behind` drops its `head()` call (2 gits instead of 4; a `.git` change now runs 4 gits instead of 6).
- crates/vr-ide/src/git.rs — the discovery thread calls `is_parent_repo()` (one statement, rustfmt reflowed it).
- crates/vr-ide/src/remote_git_tests.rs — bounded-retry oracle counts `symbolic-ref` (HEAD) and `@{upstream}` (ahead/behind) = tries each; comment of the branch-retry test.
- crates/vr-git/tests/exec.rs — new `ahead_behind_runs_two_gits_and_is_none_when_detached_unborn_or_without_upstream`, `the_parent_repo_label_needs_no_lookup_after_discovery`, helper `runs_since`; `discover_resolve_and_stamps_go_through_the_exec` on the new API.
- crates/vr-git/tests/read.rs — `parent_repo_is_reported` on the new API.
- .ai-dev-team/capabilities.md (main tree) — vr-git line: `is_parent_repo()`, ahead_behind = 2 gits.

## Deviations
- API: `Repo::is_parent_repo_of(&self, root)` became `Repo::is_parent_repo(&self)`. Reason: the review's fix ("Repo keeps the canonical start; no second lookup, no compare-as-given fallback") leaves the `root` argument with nothing to do; the only caller (vr-ide git.rs:1082) passes the same `root` it discovered from. Reading kept: smallest change that removes the lookup. The label for a root that is a file at the top is now "not parent" (start = its folder); no caller passes a file.

## Out of scope
- `cleanup::cat::projects::tests::a_target_git_*` (unowned load red): not in this task's filters, not seen in any run here.

## Self-review
- Detached: `rev-parse --abbrev-ref --symbolic-full-name @{upstream}` exits 128 ("HEAD does not point to a branch") -> None; tested. Unborn with an upstream configured: `@{upstream}` resolves, `rev-list HEAD...@{upstream}` exits 128 -> None; tested. No upstream and upstream ref missing -> `@{upstream}` exits 128 -> None; tested. On a branch: (origin/main, 1, 0) as before.
- A real error (timeout, i/o) of either remaining git still returns Err (the `?` on `run_code`) -> retry path unchanged; the remote bounded test proves the `@{upstream}` read is retried `tries` times and the branch still shows.
- `start` is the value discovery already checked with `start.starts_with(&top)`, so `start != workdir` equals the old `root != workdir && root.starts_with(workdir)` for a folder root whose lookup succeeds; for a failed lookup the label is now right (tested) instead of off.
- Remote places: the same `Repo` API runs through `Options::exec` (exec.rs tests use the Recorder exec; remote_git_tests use the server exec).
- BASE-56 (simplest sufficient): no new option or abstraction; one field, one method replaced, one call removed.
- Worker cache keys/coalescing (worker.rs) unchanged: Head and AheadBehind stay separate requests; nothing in worker.rs needed a change.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: repo.rs, vr-ide git.rs (1 call), remote_git_tests.rs, vr-git tests exec.rs/read.rs only; no forbidden file (ssh_conn/*, status_bar.rs, remote_guard.rs, commands/*, i18n) touched |
| BASE-2 | pass | Head/AheadBehind/Reply shapes unchanged; `is_parent_repo` change recorded under ## Deviations with its one caller updated |
| BASE-3 | pass | red.log: both new tests FAILED on base code for the right reason (step 2); remote oracle proven by mutation (step 6) |
| BASE-4 | pass | ## Evidence (vr-git, vr-ide git tests, guard output) |
| BASE-5 | pass | every cargo run through run-heavy.sh as a background task; nothing left running |
| BASE-6 | pass | added comments state behaviour (repo.rs ahead_behind doc, `start` field doc, test docs); none tell history |
| BASE-14 | pass | cargo runs as background tasks, waited by notification, no polling |
| BASE-16 | pass | ## Reuse: discovery's `start` reused; HEAD read not repeated; Recorder reused |
| BASE-19 | pass | notes created before the first edit; progress steps 1-6 |
| BASE-20 | pass | `grep -rn is_parent_repo crates` before/after: one caller + 2 tests, all moved |
| BASE-24 | pass | no git add/rm/stash/checkout run |
| BASE-25 | pass | guard as written: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0 (guard.log) |
| BASE-32 | pass | D-LT-1 / review_LT-GITMISC items 25-26 followed (drop head() from ahead_behind; keep start in Repo) |
| BASE-38 | pass | rustfmt run only on repo.rs, exec.rs, read.rs, remote_git_tests.rs, git.rs (git.rs diff = my statement only) |
| BASE-51 | pass | backup/repo.rs.base and backup/repo.rs.final; mutation undone with cp, `cmp` ok (step 6) |
| BASE-54 | pass | target, logs, backups only in $TEAM_WS/qa-artifacts/GIT-AB/ |
| COST-1 | pass | cargo via run-heavy.sh (step 2-6 commands) |
| COST-3 | pass | no sleep/poll loops |
| COST-5 | pass | all background tasks ended (exit reported); nothing left running |
| COST-8 | pass | batched reads; one Edit pass per change area; no scripts writing project files |
| COST-16 | pass | full output in qa-artifacts/GIT-AB/*.log; trimmed in ## Evidence |
| COST-26 | pass | only `cargo test -p vr-git` and `vr-ide --lib -- git_tests remote_git_tests` (+ single-test mutation runs) |
| COST-31 | pass | ## Failure cases before code; ## Self-review |
| USER-13 "vr-ide code is the primary decision maker; every decision code can make deterministically is made by code." | pass | ahead/behind None and the parent label are decided in code from git exit codes / discovery's start (repo.rs), no model judgement |
| USER-21 "tests, test data, comments and notes never name the user's other projects, customers, hosts, key files, accounts or company; use neutral placeholders (project-a, /home/user)." | pass | new tests use `/vr-git-parent-not-on-disk-<pid>`, branch names main/fresh/gone, origin; no real names |

n-a: BASE-7 (no commit in this task; leader commits) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-9, BASE-23, BASE-41, BASE-43 (no input boundary, auth or access rule; read-only local git calls) · BASE-11, BASE-12, BASE-13 (no tree-wide git op, no other repo written, no untracked file deleted) · BASE-15 (stopped no process) · BASE-18 (no sub-agents started) · BASE-21 (no secrets in output) · BASE-22 (no new external name: env var, key, route, table) · BASE-26 (not a rewrite) · BASE-27, BASE-30 (no shared database or demo data) · BASE-28 (only project-owned code) · BASE-29, BASE-40 (no browser session, no outward write) · BASE-31 (no container) · BASE-33 (no reliance on another system's state) · BASE-34 (no step was denied) · BASE-35, BASE-52 (leader/user-rule duties; no repeated complaint here) · BASE-36 (no app-scope change) · BASE-37 (not a runtime defect found on the running app; review finding, proven by tests) · BASE-39 (no schema) · BASE-42 (no test-runner settings changed) · BASE-44 (no client fake adapter) · BASE-45 (brief names no AC-n) · BASE-46 (no runtime walk; test evidence is on the final tree) · BASE-47 (no computed shown value changed: same ahead/behind numbers, label now correct on a failed lookup only; reader = git.rs:1082) · BASE-48 (no machine state reported) · BASE-49 (no installed program's usage probed) · BASE-50 (developer, not a verifier) · BASE-53 (no stored value with reset) · BASE-55 (no screen) · COST-2, COST-6, COST-7, COST-11, COST-19, COST-20, COST-21, COST-24 (no UI/qc checks, audits, browser or e2e) · BASE-10, COST-4, COST-9, COST-10 (merged into COST-26 / COST-5; related set = the vr-git tests and the vr-ide git test modules covering repo.rs and its caller) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader duties) · COST-13 (no throwaway scripts) · COST-14 (no CI or deploy wait) · COST-15, COST-17 (no goldens) · COST-18 (no full-suite run) · COST-23 (no run over 30 min) · COST-25 (no load generator) · COST-28 (no flake seen) · COST-30 (reviewer duty) · COST-37 (one shared target dir for this task) · COST-38 (build_mode per-task) · COST-39 (no process outlives its command)
