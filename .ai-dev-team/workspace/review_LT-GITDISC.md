# Review LT-GITDISC (team/lt-gitdisc @f0a3ebf1, base 239f4861)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[minor] crates/vr-remote/tests/git.rs:262, :525, :593 - task id and history wording in test comments
Scenario: `// LT-GITDISC: a lookup the link cannot make is an error ...` and two `/// LT-GITDISC: ...` doc comments. No other board task id (`LT-*`, `RM-*`, `S2-*`) appears anywhere under `crates/`; D-NOAI-15 removed history wording from tests and comments, and the notes' BASE-6 row says task ids were removed (production only). Nothing a user can see.
Fix: drop the `LT-GITDISC:` prefixes and keep the sentences that say what the test checks.

No blocker or major finding.

## Caller check (changed mapping: missing vs failed call)
- The mapping lives in `crates/vr-remote/src/git.rs` (`impl GitExec for RemoteGit`), not `fs.rs`; `fs.rs` is untouched. Explorer, editor open and search do not go through `GitExec` (their remote path is `fs.rs` / `fs_cache.rs`, unchanged), so nothing there gets the new `Err`.
- Every `GitExec::probe` / `canonicalize` caller in the workspace:
  - `vr-git repo.rs discover_with`: the root probe, the start canonicalize and the work-tree canonicalize now pass `?`. Its only caller is `vr-ide git.rs:1075` (`spawn_discovery`). `Timeout | Io` goes to `retryable` (LT-GIT), `ShutDown` is not retried and ends as "no repo", the same as before.
  - `vr-git repo.rs is_parent_repo_of` and `canonical_lenient`: `.ok().flatten()` keeps the old fallback. Same behavior as before, and `relative` is already queued for LT-GITMISC.
  - `vr-git exec.rs Git::probe` (the worker's stamps, `worker.rs:235/247`): `unwrap_or_default()` plus `resize` gives all-missing, the same value the old `RemoteGit` returned. No change.
  - `vr-ide git.rs:1089` `.git` probe: `Err` gives `dot_git_dir = Some(false)` and `retry |= retryable`. `watch_unborn(Some(false))` returns early and never removes an existing `.git` watch, so no watch is lost in the window before the retry.
  - `vr-server git.rs:115`: `LocalRunner::probe` never returns `Err`, so the `RpcError::Io` mapping can never run. It is needed only for the type.
- `RpcError::Io` counted as unresolvable on `OpenRoot`: only the server builds it (grep finds no client-side `RpcError::Io` in `vr-remote/src`). A broken link gives `Disconnected`, `Timeout` or `Cancelled`, which are all `Err`. The transient-EIO case is queued for LT-GITMISC.
- Retry cap: no new loop. Both new error sources feed `Discovered.retry`, and `drain_discovered` bounds that with `next <= RETRY_TRIES`. The bounded test runs with `git.retry = ZERO` and ticks 500 ms after the last try, so unbounded retries would show up as `seen > 1 + RETRY_TRIES`. It is a real oracle.
- Lost update: a failed lookup is never cached (`canon` is filled only on success, and the test checks that the next call sends a new `OpenRoot`). A stale discovery is dropped by the generation check. A `look_again` that arrives during a failing try starts discovery at once and does not use up a try.

## Oracles changed
- `a_link_that_is_down_is_an_error_not_a_hang`: `None` changed to `Err(Io)`. Correct: the link was down, so whether the path exists is unknown. The old oracle pinned the defect.
- `shutdown_cancels_...`: `None` changed to `Err(ShutDown)`. Correct, and `retryable` leaves it out, so a closed handle does not cause a retry storm.
- `src/exec.rs` spy: `None` changed to `Ok(None)` (the same meaning). No assertion was weakened.
- Strength: 3 of the 4 vr-ide tests failed on the old code (red.log). The root-probe vr-ide test also passed on the old code, because the helper's `OutsideRoot` maps to `Io` and was retried; its doc comment says so. `vr-git tests/exec.rs::a_failed_lookup_is_a_discovery_error_not_no_repo` pins the root probe instead (it fails under mutation M1probe).

## Files read
- `git diff 239f4861..f0a3ebf1`: every file
- `crates/vr-ide/src/git.rs`: 1040-1130, 1224-1260, 1347-1375, 1735-1790
- `crates/vr-git/src/worker.rs`: 225-260
- `crates/vr-server/src/git.rs`: 69-135, 320-335
- `crates/vr-proto/src/msg.rs`: `RpcError`
- `crates/vr-remote/src/error.rs`: `RemoteError`
- `crates/vr-ide/src/remote_git_tests.rs`: 1020-1185
- `$TEAM_WS/04_dev_LT-GITDISC.md`, `$TEAM_WS/decisions.md` (D-LT-1), `$TEAM_WS/02_tasks-noai.md` (row)

## Rule check LT-GITDISC
| Rule | Result | Evidence |
|---|---|---|
| BASE-32 | pass | D-LT-1 (opening the rows) is unaffected. The design choices (the trait returns `Result`; an `OpenRoot` NotFound/NotDir/Denied/BadPath/OutsideRoot/Io answer is `Ok(None)`) are written in the notes, and the EIO case is queued for LT-GITMISC. No user decision is needed (reversible, in-repo). |
| LOST-UPDATE | pass | Each lookup that could end in a final "no repo" (`repo.rs:66,74,106`; `git.rs:1089`) now goes to the retry path. A failure is not cached (`vr-remote/src/git.rs` canonicalize). `watch_unborn(Some(false))` never drops a watch. The generation check drops stale results. |
| LIFE | pass | No new thread, timer or cache. The retry runs on the LT-GIT `retry_at` tick and is capped by `RETRY_TRIES`; tested with a zero delay (`remote_git_tests.rs` bounded test). |
| Oracle strength | pass | red.log shows 3 tests failing on the old code. The root probe is pinned by the vr-git test (M1probe). The 7 mutations each made a test fail. The two stricter vr-remote oracles are correct (see above). |
| BASE-16 | pass | `retryable`, `RETRY_TRIES` and `retry_delay` are reused unchanged. `lookup_error` repeats `run_error`'s timeout/shut/other mapping but adds `what` and an `Ok(None)` split, so it is not a duplicate of logic that must stay in one place. |
| COST-31 | pass | Each failure case in the notes has a test. Every caller of the changed mapping is checked above. |
| BASE-6 | fail (minor) | The task id appears in 3 test comments (finding above). |

APPROVED
