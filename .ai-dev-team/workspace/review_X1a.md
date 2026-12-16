# Review X1a — Git status per file API (code + security)

Scope: `git -C .worktrees/x1a show 3f1ae63` (8 files). Read independently given the two safety-check flags: every hunk is in scope; no guard was weakened, no test disables a check (security.rs only adds `status` to the hostile-config sweep and a new control-sprung submodule-filter test; exec.rs only adds `status` to the seam sweep; the allow-list only gains one row plus a stricter required-words check).

## Findings

[major] crates/vr-git/src/worker.rs:162 + crates/vr-git/src/status.rs:152 — a slow status holds Head/LineChanges for up to 10 s on every file event, and `--untracked-files=all` forces the slow case
Scenario: the user opens `~/work/foo` (no repo of its own) inside a `$HOME` dotfiles repo, which vr-ide uses as the parent repository (`is_parent_repo`). Such repos usually set `status.showUntrackedFiles=no`; `--untracked-files=all` on the command line overrides it, so each `Request::Status` walks all of `$HOME`. It runs on the worker's main thread with no cancel. It then hits the 10 s auto timeout, and the `Err` is not cached, so it runs again. Every `invalidate_path` (each save) queues it again, so `Head`/`LineChanges` replies wait up to 10 s after each save. The gutter and branch label lag, and the explorer gets no status (the feature does not work there). This only shows once X1 issues `Request::Status`, but both causes are in this task's files. It also widens what the helper returns: in the parent-repo case the remote `status` lists untracked and ignored names across the whole parent work tree, outside the open roots. Before, only tracked names were listed (ls-files/ls-tree). Impact is low because the helper also gives a PTY.
Fix: (1) run `Request::Status` on its own lane. Reuse `Lane` (one waiting, one running), and let a newer Status cancel the running one, the way `cancel_file_blame` kills its git. Head/LineChanges then never wait behind it. (2) When the repo is a parent repo, scope the call to the opened folder with `-- <root-rel>`: add `--` to the `status` row (path_ok already checks paths after it). Or pass `--untracked-files=no` (one more allowed word) when the work tree is a parent repo.

[minor] crates/vr-git/src/status.rs:193 — a rename whose new path is deleted in the work tree drops `from`
Scenario: `git mv a/x b/x; rm b/x` gives `2 RD … b/x\0a/x`, which becomes `Deleted` at `b/x`. `from` is discarded, so folder `a` shows no change dot although its file left HEAD. X7 also loses the original path it would need to revert.
Fix: also roll up `from` in this case. For example, keep `Renamed { from }` and expose the work-tree `D` separately, or have `Status::new` mark `from`'s ancestors for this record too.

[minor, uncertain] crates/vr-git/src/status.rs:147 — a false `Modified` in repos with clean filters (git-lfs, git-crypt)
Scenario: the filters are blanked by design (SEC-3), and `GIT_OPTIONAL_LOCKS=0` means vr-ide never refreshes the index. A stat-dirty file whose content did not change is therefore compared raw against the cleaned blob: an LFS pointer, or ciphertext. Examples are an edit-then-undo save of a git-crypt file, or racily-clean entries right after a clone. Such a file reads `Modified` until the user's own git rewrites the index. Plain `git status` shows it clean.
Fix: a cheap fix is to document it on `Status`/`FileStatus::Modified` as a known limit and flag it to X1/X7, since X7's Revert must not trust it alone. A full fix costs an extra `check-attr filter` read (one more allow-list word) to mark filtered paths "unknown".

Checked and found sound:
- Field counts of `1`/`2`/`u` (9/10/11) and the path-then-origPath order of `-z` renames.
- `?`/`!` trailing-slash rows; non-UTF-8 handled through `core.quotePath=false` + `-z` + `path_from`.
- Output over the cap (local `TooLarge` and server `truncated`) gives an empty truncated `Status`, so no half record is parsed.
- The entry cap cuts at a record boundary.
- The ancestor-marking break is correct because chains are always inserted whole.
- The `REPO_WIDE_KINDS` renumbering is consistent with `retain` (worker.rs:428).

## Security (vr-git threat model, capabilities.md vr-git line)
- `status` goes through `Repo::run` → `cmd::Git::run_ok` with absolute git, setsid/group kill, the GIT_* allowlist, and the `FIXED_CONFIG` + driver blanking via GIT_CONFIG_COUNT. That includes `core.fsmonitor=false` (the existing `core_fsmonitor_never_runs` now actually covers a read), `core.hooksPath=/dev/null`, the pager, `protocol.allow=never`, `GIT_ALLOW_PROTOCOL=none` and `GIT_NO_LAZY_FETCH=1`.
- `GIT_OPTIONAL_LOCKS=0` means no index or untracked-cache write, and so no `post-index-change` hook.
- `--ignore-submodules=dirty` is required by `check_args`. With it git compares only the gitlink commit (an in-process ref read) and never spawns `status` in a submodule with its own config. The new test proves this against a plain-git control.
- Nested non-submodule repos are only detected, never entered.
- Remote: vr-server runs the same `check_args` + `LocalRunner`. The allow-list stays tight: no `--`/pathspec, no v1/`traditional`/`none`, exact words only, and `ALWAYS_REFUSED` is unchanged.
- No manifest change, so no dependency audit.

## Files read
- `git show 3f1ae63` (all 8 files)
- crates/vr-git/src/read_commands.rs:1-200
- crates/vr-git/src/parse.rs (helpers)
- crates/vr-git/src/cmd.rs:70-140, 290-380, 425-460
- crates/vr-git/src/worker.rs:85-270, 380-470
- crates/vr-git/src/repo.rs:175-181
- crates/vr-server/src/git.rs:1-30, 80-150, 176-214
- capabilities.md:118
- decisions.md D-UX4-1..5
- 02_tasks-ux4.md rows
- 04_dev_X1a.md

## Rule check X1a
| Rule | Status | Evidence |
|---|---|---|
| BASE correctness | fail | Parser and roll-up are correct for every listed failure case. Fails on the major above (main-lane status plus forced `--untracked-files=all` in parent repos). |
| BASE-16 reuse | pass | Reuses `Repo::run`/`cmd::Git`, `Options.exec` (`Remote::git_exec`), `parse::{fields,path_from,os,parse_err}` and the existing worker. No new spawn path, no proto change. |
| SEC (vr-git threat model) | pass | The status call is covered by FIXED_CONFIG, driver blanking, `GIT_OPTIONAL_LOCKS=0`, and `--ignore-submodules=dirty` required in `check_args`; tests in security.rs. The allow-list is as tight as before plus one exact row. |
| USER-13 | pass | Untracked/ignored mode, XY mapping, truncation and roll-up are all decided in code. |
| COST-31 failure cases | pass | Every brief case is mapped to a test. Time limit is n-a with a reason (existing runner). |

CHANGES_REQUESTED X1a

## Re-check fix round 1 (c97745d6)

- F1 major: closed.
  - `Request::Status { folders }` now runs on its own `vr-git-status` lane, uncached, so Head/LineChanges no longer wait behind it.
  - A newer Status for other folders kills the running git through the existing runner's cancel and process-group kill (`Git::auto_cancellable`, `status_in_cancellable`).
  - A parent repo with no folders given is scoped to the discovery start folder through `-- <rel>`. `status_scope` resolves every folder through `Repo::relative`: canonical, inside the work tree, `Normal` components only, or `OutsideRepo`.
  - Allow-list: the `status` row gains only `--`. The required words are unchanged, and paths after it go through `path_ok`; pathspecs are literal (`--literal-pathspecs` and `GIT_LITERAL_PATHSPECS=1`). The unit test refuses `../outside`. The new tests are red-proven: a worker test that the main lane answers while a status runs, the cancel for other folders, and the parent-repo scope. No guard was weakened. The `slow_for` shim already existed.
- D-UX4-7 (a newer Status for the same folders waits): agreed. The lane keeps at most one waiting and one running request, and the waiting one is replaced. With the 10 s auto timeout and the folder scope, an answer always arrives within one run plus the wait. Killing the running status on every event could leave a busy tree (a build writing files) without an answer at all. Same rule as the blame lane.
- F2 minor: closed. `2 RD` keeps `Renamed { from }` plus `StatusEntry.missing`, `from` rolls up, and a real-git test covers it.
- F3 minor: closed as documented. The limit is stated on `FileStatus::Modified`, including that a discard action must not rely on it alone; X7 must honour that.

New finding:

[minor] crates/vr-git/src/status.rs `status_scope` — more than `STATUS_MAX_FOLDERS` folders falls back to the whole work tree, even for a parent repo
Scenario: 33 or more folders inside a `$HOME` dotfiles repo widen the read to all of `$HOME`. That brings back the slow walk and the names outside the roots, now on the status lane, so the other reads are no longer held up. This is unlikely: it needs more than 32 roots in one parent repo.
Fix: for a parent repo, cap the folder list or split it into several calls instead of widening, or fall back to the start folder.

## Rule check X1a (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE correctness | pass | F1 and F2 fixed with real-git and worker tests; the remaining finding is minor |
| BASE-16 reuse | pass | Reuses `Lane`, `run_lane`, `Repo::relative`, `Git::canonicalize` and the runner's cancel; no new spawn path |
| SEC (vr-git threat model) | pass | Only `--` was added; paths after it go through `path_ok` and are literal; the required words are kept; no new option word |
| USER-13 | pass | Scope, fallback, and cancel versus wait are all decided in code (D-UX4-7) |

APPROVED X1a

## Re-check quick pass 1 (fd72f620, .worktrees/x1aqp)

- The round-1 minor (more than 32 folders widened a parent repo to the whole work tree) is closed.
  - `status_scope` keeps the whole-tree fallback only for a repo that is not a parent repo.
  - A parent repo is read in chunks of `STATUS_MAX_FOLDERS` through `status_chunk`, the same argv as before, so the allow-list is unchanged.
  - Every chunk shares the caller's cancel flag (`Limits` clone), so a newer status for other folders still kills it.
  - A truncated chunk, or a merged total over `STATUS_MAX_ENTRIES`, gives an empty truncated `Status`.
  - The new test `a_parent_repo_status_of_many_folders_never_widens_past_them` (33 folders) shows that nothing outside them is listed.

Notes, not blocking (minor):
- [minor] crates/vr-git/src/status.rs `status_with` — the dedupe by path also drops a second row for the same path within one chunk. Scenario: after `git rm --cached f`, git prints both `1 D. … f` and `? f`. A single call keeps both rows and `get` answers `Untracked`. A chunked parent-repo read keeps only the first row, so it answers `Deleted` and `changes()` lists one row. Fix: dedupe only across chunks (skip a path already taken from an earlier chunk), or dedupe on (path, status).
- [minor] The timeout applies per chunk: n chunks can run for n × 10 s. This happens on the status lane, so the other reads are not held back and the call stays cancellable. The merged order is git's order per chunk, not a global tracked/untracked/ignored order; the `Status` doc could say so for X7's list.

## Rule check X1a (quick pass 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE correctness | pass | Parent repo never widens past the given folders (new test); remaining notes are minor |
| BASE-16 reuse | pass | Reuses the same `status_chunk` runner call; no new spawn path |
| SEC (vr-git threat model) | pass | Argv unchanged (paths after `--` through `path_ok`); no names listed outside the opened folders |
| USER-13 | pass | Chunking and truncation are decided in code |

APPROVED X1a

## Re-check quick pass 2 (995025e7, .worktrees/x1aqp)

- Same-group second row: closed. `status_with` now snapshots the paths of earlier groups (`earlier = seen.clone()`) and skips only those. Both rows git prints for a path within one group are kept, for example `1 D.` and `? f` after `git rm --cached f`. The new test `a_chunked_parent_repo_read_keeps_both_rows_of_a_path` compares the chunked read with a single call, and was shown failing before the fix.
- Order and timeout doc: closed. The `Status` and `changes()` docs now state git's order within each group, that a path already listed by an earlier group is skipped, and that the timeout applies to each group.
- Nothing new. Copying `seen` once per group is at most ceil(folders/32) copies of at most 100k paths, so there is no finding.

## Rule check X1a (quick pass 2)
| Rule | Status | Evidence |
|---|---|---|
| BASE correctness | pass | Chunked read equals the single-call rows (new test) |
| BASE-16 reuse | pass | No new runner path |
| SEC (vr-git threat model) | pass | Argv unchanged |
| USER-13 | pass | Merge rule decided in code |

APPROVED X1a
