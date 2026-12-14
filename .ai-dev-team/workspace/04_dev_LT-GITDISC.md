# LT-GITDISC remote discovery: a failed probe / canonicalize call read as "no repo"
- Worktree: /home/rainy/DEV/vr-ide/.worktrees/lt-gitdisc (branch team/lt-gitdisc at 239f4861)
- Files changed: (filled at the end)
- Tests added: (filled at the end)
- Commands run + result (trimmed output): see `## Evidence`.
- Deviations from the plan (with reason): (filled at the end)
- Out-of-scope issues noticed: (filled at the end)

## Progress
- step 1: read the board row, LT-GIT notes (split line 11/23), vr-git repo.rs `discover_with`, exec.rs (`GitExec` seam), vr-remote git.rs (`RemoteGit::probe` / `canonicalize`), vr-ide git.rs discovery + retry (`retryable`, `drain_discovered`), remote_git_tests.rs fakes, vr-remote tests/git.rs.
- finding: the probe / canonicalize mapping the row names lives in `crates/vr-remote/src/git.rs` (`impl GitExec for RemoteGit`), not `fs.rs`; `fs.rs` has no part in it.
- step 2 (measure, red): 4 tests in remote_git_tests.rs with a fake `FailLookup` over the real helper exec that answers a failed lookup exactly as `RemoteGit` did before the fix (`probe` -> every path `None`, `canonicalize` -> `None`). Run on 239f4861 + tests only (log `qa-artifacts/LT-GITDISC/red.log`): 1 passed, 3 FAILED:
  - `remote_git_a_discovery_whose_folder_lookup_fails_is_looked_for_again` FAILED `timed out waiting for branch` (60 s): one failed canonicalize of the root = "no repo" for good — the row's lost update, measured.
  - `remote_git_a_dot_git_probe_that_fails_is_looked_at_again` FAILED `timed out waiting for the .git folder watch`: one failed probe of `<root>/.git` (asked after a "no repo") = the `.git` folder never watched, so a repo made in it later is never seen — same class, in `git.rs`'s discovery thread.
  - `remote_git_a_folder_lookup_that_keeps_failing_is_tried_a_bounded_number_of_times` FAILED `timed out waiting for the last discovery`: a failed lookup is never tried again (1 try, not 1 + RETRY_TRIES).
  - `remote_git_a_discovery_whose_folder_probe_fails_is_looked_for_again` passed: a failed probe of the root makes vr-git look in the root's parent; the helper refuses git there (`OutsideRoot`, `check_cwd` allows a root, beneath one, or its parent repo only when the root holds no `.git`), which `RemoteGit::run` maps to `Io`, which LT-GIT retries. So over the real helper a failed root probe was retried by accident; the discovery itself still answered "look in the parent", pinned deterministically at vr-git level (`tests/exec.rs::a_failed_lookup_is_a_discovery_error_not_no_repo`, red by mutation below).
- step 3 (design): the seam had no way to say "the call failed" (`probe -> Vec<Option<_>>`, `canonicalize -> Option<_>`), so the fix changes `GitExec::probe` / `canonicalize` to return `vr_git::Result<…>`: `Ok(None)` = missing / unresolvable (an answer), `Err` = the call could not be made. Chosen over extra `try_*` trait methods with defaults because every wrapper exec (the test spies) would then silently drop the error by delegating to the infallible method. `Repo::discover_with` propagates the three lookups with `?`; vr-ide's LT-GIT retry (`retryable`: `Timeout | Io`, `RETRY_TRIES` 3, backoff from `RETRY_FIRST`) does the rest unchanged.
- step 4 (green): files prepared in `qa-artifacts/LT-GITDISC/next/` while the red build ran, then copied in (no file changed in the worktree since the red copy).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| bounded retry of a failed discovery | crates/vr-ide/src/git.rs (`retryable`, `RETRY_TRIES`, `retry_delay`, `drain_discovered`) | reused unchanged: a discovery `Err(Timeout | Io)` is already retried; the fix makes the failed calls reach it as errors |
| a fake exec that fails some calls | remote_git_tests.rs `FailFirst` | pattern reused for a fake that fails probe / canonicalize |
| remote error -> GitError mapping | vr-remote git.rs `RemoteGit::run_error` | same mapping rules (timeout -> Timeout, shut -> ShutDown, rest -> Io) |

## Failure cases
- lost update, canonicalize: a failed canonical lookup of the root ends discovery as `Ok(None)` (final "no repo") -> test `crates/vr-ide/src/remote_git_tests.rs::remote_git_a_discovery_whose_folder_lookup_fails_is_looked_for_again`; mapping `crates/vr-remote/tests/git.rs::git::canonicalize_maps_a_failed_call_to_an_error_and_a_missing_path_to_none` (+ the down-link / shutdown tests' oracles).
- lost update / wrong answer, probe: a failed probe of the root makes discovery look in the root's parent (another repo shown, or "no repo") -> test `remote_git_tests.rs::remote_git_a_discovery_whose_folder_probe_fails_is_looked_for_again`; mapping `crates/vr-remote/tests/git.rs::git::probe_maps_a_failed_call_to_an_error`.
- lost update, work-tree canonicalize after rev-parse (`git.canonicalize(top)` failing) -> test `crates/vr-git/src/repo.rs` unit `discovery_reports_a_failed_lookup_as_an_error` (fake exec, every lookup position).
- retry storm: a lookup that keeps failing is retried `RETRY_TRIES` times with the LT-GIT backoff, then nothing more runs -> test `remote_git_tests.rs::remote_git_a_folder_lookup_that_keeps_failing_is_tried_a_bounded_number_of_times` (both lookups).
- an answer kept as an answer (no retry where there is nothing to retry): a missing / not-a-folder / denied path stays `Ok(None)`; no git on the server stays "missing" for the probe (GitNotFound comes from the run) -> tests `crates/vr-remote/tests/git.rs::git::canonicalize_of_a_missing_path_is_none` (unchanged oracle), `no_git_on_the_server_is_git_not_found_and_probes_still_answer` (unchanged oracle), `canonicalize_maps_a_failed_call_to_an_error_and_a_missing_path_to_none`.
- shutdown: a lookup after `shutdown` answers `ShutDown` (not retried, not "missing") -> test `crates/vr-remote/tests/git.rs::git::shutdown_cancels_what_runs_and_refuses_later_calls_without_sending` (oracle made stricter: was `None`).
- thread leak (LIFE): no new thread; the retry is LT-GIT's timer on the UI tick (`retry_at`), one discovery thread per try as before -> covered by the bounded test (count of lookups == tries) ; n-a for a new thread.
- oracle loosening: no existing assertion weakened; the two `None` oracles of a failed call (down link, shutdown) become `Err` (stricter) — listed in `## Oracles changed`.
- stamp probes (worker cache) on a failed call: still "missing" (the stamp differs from a real answer's, so the cache is asked again; never a stale hit) -> test `crates/vr-git/src/exec.rs::tests::a_failed_lookup_stays_an_error_and_a_failed_stamp_probe_reads_missing`.
- `.git` probe of a root without a repo (vr-ide discovery thread) failing -> test `remote_git_tests.rs::remote_git_a_dot_git_probe_that_fails_is_looked_at_again`.

## Progress (cont.)
- step 5 (evidence): mutations, git_ x3 + once under load, vr-git, vr-remote lib + git, vr-server git, clippy, fmt — see `## Evidence`. After that run, comment-only edits (no history wording, no task id in production comments); `cargo fmt --all -- --check` exit 0 after them.

## Summary
- Files changed (worktree, uncommitted; +534 / -100):
  - `crates/vr-git/src/exec.rs`: `GitExec::probe -> Result<Vec<Option<PathProbe>>>`, `GitExec::canonicalize -> Result<Option<PathBuf>>` (`Ok(None)` = missing / unresolvable, `Err` = the call was not made); `probe_with` / `canonicalize_with` / `Git::canonicalize` return `Result`; `Git::probe` (worker cache stamps) maps `Err` to all-missing. Unit tests: `Spy` updated, new `Down` fake + test.
  - `crates/vr-git/src/repo.rs`: `discover_with` propagates the root probe, the start canonicalize and the work-tree canonicalize with `?`; `is_parent_repo_of` and `canonical_lenient` keep their fallback (`.ok().flatten()`).
  - `crates/vr-git/src/cmd.rs`: `LocalRunner` impl returns `Ok(..)` (a local probe is never a failed call).
  - `crates/vr-git/tests/exec.rs`: `Recorder` `fail: Option<(kind, n)>` hook + `a_failed_lookup_is_a_discovery_error_not_no_repo`. `crates/vr-git/tests/place.rs`: fake signature only.
  - `crates/vr-remote/src/git.rs` (the real mapping; the board named fs.rs, which has none): `lookup_error` (shut -> `ShutDown`, timeout -> `Timeout(what)`, rest -> `Io`); `unresolvable` = `OpenRoot` answers NotFound / NotDir / Denied / BadPath / OutsideRoot / Io -> `Ok(None)` (parity with a local `canonicalize` failing); probe: `NoGit` stays an answer (paths missing), an unexpected answer or any other error -> `Err`; shut handle -> `Err(ShutDown)`. Nothing cached and no `CloseRoot` for a failed lookup.
  - `crates/vr-remote/tests/git.rs`: failed-call oracles made stricter (see `## Oracles changed`); answers wrapped in `Ok`; 2 new tests.
  - `crates/vr-server/src/git.rs` (1 call site, outside the brief's list, forced by the trait change): `runner.probe(..)` error mapped to `RpcError::Io { msg: "git probe" }` (the local runner never errs).
  - `crates/vr-ide/src/git.rs` (allowed by the brief; LT-GIT retry design unchanged): discovery thread's `<root>/.git` probe — a failed call sets `retry` via `retryable` instead of reading "no .git folder"; `#[cfg(test)] unborn_watched()`.
  - `crates/vr-ide/src/remote_git_tests.rs`: 6 fakes' signatures; `Lookup`, `FailLookup`, `lookup_failing_place(_at)`; 4 tests.
- Tests added: vr-ide `remote_git_a_discovery_whose_folder_lookup_fails_is_looked_for_again`, `remote_git_a_discovery_whose_folder_probe_fails_is_looked_for_again`, `remote_git_a_dot_git_probe_that_fails_is_looked_at_again`, `remote_git_a_folder_lookup_that_keeps_failing_is_tried_a_bounded_number_of_times`; vr-git `tests/exec.rs::a_failed_lookup_is_a_discovery_error_not_no_repo`, `src/exec.rs::tests::a_failed_lookup_stays_an_error_and_a_failed_stamp_probe_reads_missing`; vr-remote `git::canonicalize_maps_a_failed_call_to_an_error_and_a_missing_path_to_none`, `git::probe_maps_a_failed_call_to_an_error`.
- Deviations: (1) mapping lives in `vr-remote/src/git.rs`, not `fs.rs` (fs.rs untouched); (2) the trait change reaches `vr-server/src/git.rs` (1 line), `vr-remote/tests/git.rs`, vr-git test fakes — mechanical; (3) the `.git` probe in `vr-ide/src/git.rs` fixed too (same lost update, same thread). explorer.rs, remote_explorer tests, fs_cache.rs untouched.
- Out-of-scope issues noticed: `Repo::relative` -> `canonical_lenient` reads a failed canonicalize as "keep the given names"; for a path through a symlink one read gets `OutsideRepo` (not retried) — per read, healed by the next request; candidate for LT-GITMISC. `RpcError::Io` from `OpenRoot` (server ELOOP/EIO) is an answer (`Ok(None)`) for parity with the local runner, so a transient server EIO is not retried.

## Oracles changed
- `vr-remote/tests/git.rs::a_link_that_is_down_is_an_error_not_a_hang`: probe `vec![None]` -> `Err(Io(_))`, canonicalize `None` -> `Err(Io(_))` (stricter; the old oracle pinned the defect).
- `vr-remote/tests/git.rs::shutdown_cancels_what_runs_and_refuses_later_calls_without_sending`: probe / canonicalize `None` -> `Err(ShutDown)` (stricter).
- `vr-git src/exec.rs::probe_canonicalize_and_shutdown_go_to_the_exec`: `None` -> `Ok(None)` (same meaning). No assertion removed or weakened.

## Evidence (qa-artifacts/LT-GITDISC/; worktree's own target; CARGO_PROFILE_DEV_DEBUG=0; cargo through run-heavy)
- red (239f4861 + tests; fake = old RemoteGit answer): red.log — 3 FAILED (folder lookup `timed out waiting for branch`, dot-git `timed out waiting for the .git folder watch`, bounded `timed out waiting for the last discovery`), 1 passed (root probe; reason in step 2).
- BASE-51 (mutate.sh; each restored from `fixed/` and cmp-checked: all "restored"): M1probe / M1start / M1top -> `a_failed_lookup_is_a_discovery_error_not_no_repo` FAILED `("probe", 0)` / `("canon", 0)` / `("canon", 1)` `left: Ok(None) right: Err(Io("not connected"))`; M2probe -> `probe_maps_a_failed_call_to_an_error` FAILED `Err(Timeout) -> Ok([None])`; M2canon -> `canonicalize_maps_…` FAILED `Timeout -> Ok(None)`; M2shut -> `shutdown_cancels_…` FAILED `left: Ok([None]) right: Err(ShutDown)`; M3dotgit -> `remote_git_a_dot_git_probe_that_fails_is_looked_at_again` FAILED `timed out waiting for the .git folder watch`.
- `cargo test -p vr-ide --lib git_` x3: `ok. 62 passed; 0 failed` (6.56 s, 6.80 s, 12.22 s); under load (load.sh, 8 busy loops = nproc, test binary direct): `ok. 62 passed; 0 failed` (11.20 s).
- `cargo test -p vr-git`: all ok (30 + 7 + 3 + 14 + 29 + 9 passed, 1 ignored as at HEAD).
- `cargo test -p vr-remote --lib`: `ok. 104 passed`; `--test git`: `ok. 19 passed`. `cargo test -p vr-server --test git`: `ok. 18 passed`.
- `cargo clippy -p vr-git -p vr-remote -p vr-ide -p vr-server --all-targets -- -D warnings`: exit 0 (every crate depending on vr-git). `cargo fmt --all -- --check`: exit 0 (rustfmt only on the 10 changed files).
- Nothing left running: own background tasks completed; busy loops killed by pid in load.sh.

## Self-review
- Lost update: every place a remote lookup fed a final "no repo" (root probe, start canonicalize, work-tree canonicalize, `.git` probe) now yields `Err(Timeout|Io)` -> LT-GIT's bounded retry; answers (missing, denied, no git) stay `Ok`, so a real "no repo" is not retried.
- Retry storm: no new retry loop; `RETRY_TRIES` 3 with doubling delay bounds it (test counts exactly 1 + RETRY_TRIES lookups, none after).
- LIFE: no new thread, timer or cache; failed lookups are not cached.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | scope: vr-git, vr-remote git.rs (the real mapping) + its tests, vr-ide git.rs + remote_git_tests; vr-server 1 forced line (deviation 2); explorer.rs / remote_explorer tests / fs_cache.rs / fs.rs untouched |
| BASE-3 | pass | red.log: 3 tests red for the right reason before the fix; the 4th explained (step 2) and covered by the vr-git test, red under M1probe |
| BASE-6 | pass | comments say what the code does; history wording and the task id removed from production comments |
| BASE-14 | pass | every cargo / load run as a background task; no polling loops |
| BASE-15 | pass | stopped only my own tasks (TaskStop on 2 queued runs of mine); busy loops killed by pid |
| BASE-16 | pass | Reuse table: LT-GIT retry, FailFirst pattern, run_error rules, LT-LIST load script idea |
| BASE-19 | pass | notes from the start, progress per step |
| BASE-24 | pass | nothing staged or committed |
| BASE-25 | pass | `cargo fmt --all -- --check` exit 0; clippy -D warnings on every crate depending on vr-git exit 0 |
| BASE-38 | pass | rustfmt only on the 10 changed files |
| BASE-51 | pass | 7 mutations each red, each restored from copy and cmp-checked |
| BASE-54 | pass | logs, scripts, copies only in qa-artifacts/LT-GITDISC; build in the worktree's own target |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched reads; fix prepared in copies while the red build ran |
| COST-26 | pass | related sets only (vr-git, vr-remote lib + git, vr-server git, vr-ide git_) |
| COST-31 | pass | Failure cases each with a test, incl. the brief's lost update, retry storm, oracle loosening |
n-a: USER-22 (nothing removed). USER-13 pass (retry decided in code: `retryable` + bounded timer). USER-20 pass (cargo through run-heavy, several slots). USER-21 pass (test data `a.txt`, `o.txt`, `/repo`, `/gone`; no private names). LOST-UPDATE pass (Self-review). LIFE pass (no new thread; bounded test).

DONE LT-GITDISC
