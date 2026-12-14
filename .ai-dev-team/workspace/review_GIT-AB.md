# Review GIT-AB (commit 7dd44c3)

Verdict: APPROVED (no blocker/major). No findings.

Checks on the focus items:
- ahead_behind without head(): detached -> `@{upstream}` exits 128 -> None; unborn -> `rev-list HEAD...@{upstream}` exits 128 -> None; no upstream / missing upstream ref -> 128 -> None. Real errors (timeout/io) still propagate via `?`. Head and AheadBehind stay separate worker requests with their own stamps, so no value is cached across a ref change by this diff (the old code read HEAD at the same moment, so no new staleness).
- is_parent_repo(): `start` is the canonical start from discovery (dir, or parent of a file), checked `start.starts_with(top)` and canonical through the same exec as `workdir`. `start != workdir` equals the old `root != workdir && root.starts_with(workdir)` for a folder root; worktrees (top = worktree root), nested repos (nearest top) and symlinks (both canonical) agree. Remote repos use the same exec for both. Only change in semantics: a file root at the top now reads "not parent" (no caller passes a file; noted in the deviations).
- Callers: `grep is_parent_repo_of` finds none left in code; the single caller git.rs:1082 and 2 tests moved; capabilities.md (main tree) updated.
- Tests: red evidence in notes (red.log) for both new behaviours, mutation proof for the remote counts. The test with failing canon (call index 2+) covers the failed-lookup case.

Rules: all pass; the nits below are not findings.
- Note (minor, not filed): ahead_behind's doc says the caller relies on git's exit codes; an unborn branch whose upstream resolves is relied on to fail in rev-list, which git does (tested).

## Files read
crates/vr-git/src/repo.rs, crates/vr-git/tests/exec.rs, crates/vr-git/tests/read.rs, crates/vr-ide/src/git.rs, crates/vr-ide/src/remote_git_tests.rs, .ai-dev-team/workspace/04_dev_GIT-AB.md, .ai-dev-team/capabilities.md

## Rule check GIT-AB
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 5 files, all trace to task |
| BASE-3 | pass | red.log for both new tests, mutation for remote |
| BASE-6 | pass | comments state behaviour, no history |
| BASE-16 | pass | discovery's `start` reused, Recorder reused |
| BASE-32 | pass | D-SSH2-76 / LT-GITMISC items followed |
| BASE-47 | pass | sole caller git.rs:1082 updated; ahead_behind reader worker.rs:268 unchanged contract |
| BASE-56 | pass | one field, one method, one call removed |
| USER-13 | pass | decisions from git exit codes / discovery start in code |
| USER-21 | pass | placeholders only |
