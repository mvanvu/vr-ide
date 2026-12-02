# Review P2-8a — task git lifecycle (start_task, commit_task)

Reviewer: dev-team reviewer (read-only). Branch team/p2-8a (523e877) vs master.
Scope read: orch/lifecycle.rs, orch/tools.rs diff, vr-ide Cargo.toml/Cargo.lock, off-row vr-git-write
`branch_oid` / `changed_files` + test, against vr-git-write cmd.rs/validate.rs, store.rs `modify`/`commit_locked`,
board_md.rs `normalize_files`, sched.rs `glob_overlap`, mcp.rs `bind_root`.

## Verdict: CHANGES_REQUESTED

0 blocker, 2 major, 5 minor, 3 nit.

What holds (checked):
- The two vr-git-write additions are read-only and use the crate's own Runner (GIT_* scrubbed, FIXED_ENV with
  LC_ALL=C and GIT_LITERAL_PATHSPECS=1, FIXED_CONFIG with core.fsmonitor=false, wall timeout + group kill,
  stdout cap that errors instead of truncating). No caller-supplied option reaches argv: `branch_oid` uses a
  validated `MainBranch` after `--end-of-options`; `changed_files` takes only a path that passes
  `worktree_path` + `linked_worktree(Kind::Task)`. No write verb changed.
- `status --porcelain=v1 -z --untracked-files=all --no-renames --ignore-submodules=all` parsing is correct
  (one path per entry, no quoting under -z, nested-repo `dir/` entries dropped, ignored files excluded).
- Scope = changed ∩ globs, committed via `commit_files` (`add --` + `commit --only --`), so pre-staged
  out-of-scope files are not committed; renames split into delete + add and each half is scoped on its own;
  deletions go through `check_missing_paths`; symlinked parents, `..`, `.git`, absolute paths refused by
  `validate::rel_path`; non-UTF-8 paths never in scope. Globs are normalized ASCII with braces already
  expanded by P2-1 (`validate_path`), so Unicode/case tricks in file names can only ever fall out of scope.
- Unparseable or empty Files refused on both start and commit, before any git call.
- start_task: two concurrent starts for one ID cannot both create (existence check + git ref lock); the loser
  returns its git error without undoing the winner's worktree; a failed record undoes worktree + branch
  (`worktree remove` without --force, `branch -d`).
- Lifecycle tools are leader-only (`Kind::allowed`, tested through the socket listing and a direct worker call).
  `Started::worker_role` is a pure value; `bind_worker` needs an in-process `&McpServer`, no tool exposes it.

## Findings

1. **major — commit scope is per commit, not per branch; HEAD branch not pinned to `team/<id>`.**
   `crates/vr-ide/src/orch/lifecycle.rs:228-238` (commit_task) and `crates/vr-git-write/src/lib.rs`
   `linked_worktree` (Kind::Task accepts any `refs/heads/team/*`).
   commit_task only scopes the commit it makes. Anything already on the worktree's branch since the base
   (commits a worker or a hook made directly with `git commit`, or a `git switch -c team/other` /
   `checkout --ignore-other-worktrees team/T2` inside the worktree) rides along: the new commit sits on top
   of out-of-scope history and `runtime.commit` is recorded as if it were the row's scoped work; P2-8b's
   merge of `team/<id>` / that oid then brings those files to master. SEC-O3's purpose ("its commit holds
   only the files its row names") is defeated at branch level, and the board can record a commit that is not
   on `runtime.branch` at all.
   Fix: before `commit_files`, require `symbolic-ref HEAD == refs/heads/team/<id>` (== runtime.branch) and
   `HEAD == runtime.commit.unwrap_or(base)`; persist the base at start (Runtime has no field for it — add
   `base` or encode it, and return it in Started as today). If adding a Runtime field is out of row scope,
   add at least the branch-name check here and record a mandatory rider on P2-8b: merge_task refuses unless
   `git diff --name-only <base>..team/<id>` ⊆ the row's globs (same `glob_match`).

2. **major — a commit that was made but not recorded is reported as a plain board error.**
   `crates/vr-ide/src/orch/lifecycle.rs:238-244`. After `commit_files` succeeds, `with_board` → `s.update`
   can fail (`StoreError::Diverged` when the user edited the markdown, which store.rs treats as normal,
   Stale, ReadOnly, TooLarge, IO). The `?` returns `LifecycleError::Store`, displayed as `board: ...`, while
   the type's own contract says "Nothing was changed unless the text says so". The worktree has a new
   commit, `runtime.commit` is old/None, and a retry is refused ("no changed file ... in its Files globs"),
   so the leader has no way to learn the oid from the tool. Verdict/merge (P2-8b) key off runtime.commit.
   Fix: on a record failure after the commit, return a `Refused`/dedicated error that names the commit oid
   and the files committed ("committed <oid> but the board could not record it: <e>; call board_update / retry
   recording"), and/or make commit_task, when nothing is in scope but HEAD != runtime.commit and HEAD is
   scoped work from this row, record HEAD. Add a test with a diverged markdown between commit and record.

3. **minor — commit_task does not invalidate an existing verdict and is allowed in review/qc.**
   `crates/vr-ide/src/orch/lifecycle.rs:306-316, 240-243`. start_task clears `runtime.verdict`, commit_task
   does not, and `committable` allows Review/Qc/InProgress-with-verdict rows. A commit after an APPROVED
   verdict leaves `verdict = APPROVED` next to a new, unreviewed `runtime.commit`. Fix: clear
   `runtime.verdict` in the same update that records the new commit (or refuse Review/Qc), and note for
   P2-8b that a verdict binds to the commit it was given for.

4. **minor — the record step can leave markdown and JSON disagreeing, and the undo then removes a worktree
   the markdown says exists.** `crates/vr-ide/src/orch/lifecycle.rs:177-211` with `store.rs commit_locked`:
   the markdown is swapped in before `write_json`; if `write_json` fails, `update` returns Err after the
   markdown already shows `in progress`, and start_task removes the worktree. Rare (disk full / IO), and the
   board re-import then shows `in progress` with no runtime worktree (start refused as not startable, commit
   refused as no worktree). Fix: undo only on errors known to happen before any write (Stale, Diverged,
   ReadOnly, NoBoard, row refusals); for others keep the worktree and say so in the error text.

5. **minor — one bad in-scope file name blocks the whole commit.** `lifecycle.rs:347-357` (`scope`).
   `changed_files` can return names `validate::rel_path` refuses (newline in the name, a path that became a
   directory, a name with a symlinked parent can't appear but a newline can). If such a name matches a glob,
   `commit_files` refuses everything. Fix: in `scope`, move names with `\n`, NUL or a leading `-` into
   `left_out` (with a reason) rather than failing the commit; add a table test.

6. **minor — the glob matcher is exponential.** `lifecycle.rs:445-489` (`segments_match`, `segment_match`).
   Plain recursion over `*` and `**` with no memo: a glob such as `*a*a*a*a*a*a*a*b` against a 255-byte
   name, or several `**` against a deep tree, runs for minutes inside a tool call (the store lock is not held,
   but the call thread and the leader's CALL_LIMIT are). Globs come from the leader/user, names from the
   worker. Fix: iterative two-pointer matcher with backtrack (classic fnmatch) per segment and a DP / last-`**`
   backtrack for segments; or cap stars per glob in `validate_path`.

7. **minor — no recovery for a start interrupted between `worktree_add` and the record.**
   `lifecycle.rs:171-190`. If vr-ide dies there, the row stays queued while `.claude/worktrees/<id>` and
   `team/<id>` exist; every later start fails in `worktree_add` ("already exists") and nothing removes them
   (P2-8b cleanup only follows a merge). Fix: when the path exists, is a linked task worktree on `team/<id>`
   at the main commit and clean, adopt it (record it) instead of failing; else refuse with a message naming
   the leftover worktree and branch. Test it.

8. **nit — `changed_files` is not strictly read-only.** `crates/vr-git-write/src/lib.rs:390-418`. `git status`
   refreshes the worktree index under `index.lock` when it can, which can make a worker's concurrent git
   command fail on the lock. Fix: pass `--no-optional-locks` before `status`.

9. **nit — byte-level `?` and `[...]`.** `lifecycle.rs:460-486`. `?` and classes consume one byte, so `??`
   matches one 2-byte UTF-8 character and `[!a]` can match a lead byte. Only loosens scope for odd globs;
   match on `char`s (paths are UTF-8 by this point) to agree with git/fnmatch.

10. **nit — `bind_worker` allows rebinding.** `lifecycle.rs:129-137` / `mcp.rs:566-577`: `bind_root`
   overwrites an existing root, so a second `bind_worker` with another pid moves the grant. Not reachable by
   a worker (in-process only). For P2-12a: refuse when the grant already has a root, or document that the
   spawner calls it exactly once per token; consider having `bind_worker` revoke the token itself on refusal
   instead of leaving it to the caller.

## Tests

(run by the reviewer, run-heavy.sh, CARGO_TARGET_DIR=<wt>/target-rev, deleted afterwards)
- `cargo test -p vr-ide --lib -- orch::lifecycle orch::tools place_audit`: ok, 31 passed, 0 failed (exit 0)
- `cargo test -p vr-git-write`: ok, 9 + 34 passed, 0 failed (exit 0); target-rev deleted

Missing tests worth adding with the fixes: worker-made commit / branch switch in the worktree then
commit_task (F1); diverged markdown between commit and record (F2); verdict cleared on commit (F3); in-scope
name with a newline (F5); a pathological glob finishing fast (F6).

## Round 1

Re-checked at e2700ed (team/p2-8a). Notes: 04_dev_P2-8a.md "Round 1".

### Verdict: APPROVED

0 blocker, 0 major, 2 minor (new), 2 nit (new). The minors can go in as riders; neither lets out-of-scope
files reach master as long as P2-8b keeps its recorded rider (merge_task calls `branch_scope_ok`).

### Round 0 findings
- F1 fixed. Start records `runtime.base`. commit_task now requires `runtime.branch == team/<id>`, worktree
  HEAD ref == `refs/heads/team/<id>`, and tip == `runtime.commit` or base, all before any write, then runs
  `branch_scope_ok`. `branch_scope_ok(&Row)` diffs `base..tip` (base must be an ancestor, so a merge of
  master or a rewritten base is refused). Non-UTF-8 names count as outside. It returns the tip it checked.
  The P2-8b row carries the "must call TaskGit::branch_scope_ok" rider.
- F2 fixed. A failed record after the commit gives `Unrecorded{commit, files, cause}`, and its text names
  the oid. The tool layer passes that text through. A pending entry is recorded on the next call while HEAD
  is still that oid.
- F3 fixed: `record_commit` clears `runtime.verdict`.
- F4 fixed: `before_any_write` keeps the undo to Refused/Board/Stale/Diverged/ReadOnly/NoBoard/BadFeature.
  Store's Diverged paths unlink the temp file or swap it back, so no write remains. An adopted worktree is
  never undone.
- F5 fixed: newline, NUL and leading-'-' names go to `refused`, and the rest commits.
- F6 fixed. The tokenized matcher uses one backtrack point, at segment level and within a segment. That is
  correct for star-plus-single-item patterns with any single-item predicate. Cost is polynomial, with no
  recursion.
- F7 fixed: adoption needs `team/<id>`, the current main commit and a clean worktree. Otherwise the leftover
  is named.
- F8, F9, F10 fixed: `--no-optional-locks`, char-level `?`/classes, `bind_worker` revokes on refusal plus
  the once-per-token doc.

### Off-row changes
- `Runtime.base` (board.rs): `#[serde(default, skip_serializing_if = "Option::is_none")]` like its siblings.
  No `deny_unknown_fields` anywhere, so old JSON loads (base None). An older binary ignores the field.
  Re-import keeps runtime by row ID (store.rs:345). `is_empty` still compares with Default. No tool writes
  runtime, so the leader cannot move the base. A row started before this change has no base, and commit and
  merge refuse it with "start it again". That is acceptable, because no P2-8a row exists on any board yet.
- `task_head`: it gets `worktree_path` + `linked_worktree(Kind::Task)` first, then `symbolic-ref -q HEAD`
  and `rev-parse --verify HEAD` through the crate's Runner. Read only.
- `changed_between`: the base is a validated `Oid` (`commit_exists` first). The branch is a validated
  `Branch` after `--end-of-options`. Then `merge-base --is-ancestor <oid> <oid>` and
  `diff --name-only -z --no-renames --no-ext-diff --no-textconv <oid> <oid> --` run on trees only (no
  worktree, no filters), with diff.external="" from FIXED_CONFIG. Env, locale, fsmonitor, timeout and the
  output cap are unchanged. Read only, and hardening is kept.

### New findings
11. **minor: a worker commit that lands between the HEAD check and `commit_files` becomes the parent of the
    recorded commit.** `lifecycle.rs` commit_task (task_head check → `commit_files`). The worker runs at the
    same time as the leader. If it commits in that window, our commit sits on top and is recorded as
    `runtime.commit`. The next call's tip check then passes, because tip == recorded. The extra files are
    still caught by `branch_scope_ok`, both on the next commit_task and at P2-8b's merge gate. So master is
    safe, but the board briefly records a branch that would fail its scope check. Fix: after `commit_files`,
    check `HEAD^ == expected`. If not, record nothing and refuse, naming both oids. For P2-8b: merge the tip
    oid that `branch_scope_ok` returned, not the branch name, so a commit made after the check cannot slip in.
12. **minor: an unrecorded commit wedges the row after a restart.** `TaskGit.pending` is memory only. After
    a vr-ide restart, HEAD = X and runtime.commit = old, so every commit_task refuses ("carries commits not
    made by commit_task"). No tool can repair runtime. Fix: when HEAD != expected but `HEAD^ == expected`
    and `changed_between(expected..HEAD)` is within the globs, record HEAD (a scoped single commit is
    acceptable whoever made it). Alternatively, persist the pending oid on the row.
13. **nit: no per-ID serialization of commit_task.** Two concurrent calls for one ID can both pass the tip
    check. The second commit stacks on the first, and the later record wins, which can leave runtime.commit
    behind HEAD and then hit #12. Fix: a per-ID mutex in TaskGit (the leader rarely does this).
14. **nit: adoption keys on the refusal text** (`t.ends_with("already exists")`). Check
    `symlink_metadata(worktree)` before `worktree_add` instead of parsing vr-git-write's message.

### Tests (reviewer, run-heavy, CARGO_TARGET_DIR=<wt>/target-rev, deleted afterwards)
- `cargo test -p vr-ide --lib -- orch::lifecycle orch::tools place_audit orch::board orch::store`: ok,
  88 passed, 0 failed (exit 0). This adds board and store to the row's set for the Runtime change.
- `cargo test -p vr-git-write`: ok, 9 + 35 passed, 0 failed (exit 0).
