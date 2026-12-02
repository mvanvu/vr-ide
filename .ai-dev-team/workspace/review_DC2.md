# Review DC2 (= P4-5): the team janitor

Branch team/dc2 @ 7df58f5, diff `master...team/dc2`. Reviewer tools: Read, Bash (read-only git/grep), Skill.

## Verdict: CHANGES_REQUESTED (1 blocker, 2 major, 6 minor)

## Findings

[blocker] crates/vr-ide/src/cleanup/janitor.rs:566-581, 843 — removing the worktree also deletes its HEAD reflog, the only reference to commits that are not merged
Scenario: someone commits X in a `.claude/worktrees/w` worktree while detached, or detaches inside a branch worktree, commits, then switches back. Or someone in a detached worktree with a "commit" line runs `git checkout <a merged sha>`. HEAD is now merged, the HEAD log has a `commit` line or the branch has its own commit, the worktree has been quiet for 2 h and `status` is clean. The janitor runs `git worktree remove`, which deletes `.git/worktrees/w/logs/HEAD`. X is then unreachable and `gc` prunes it later. The result is lost work that was never merged, without any warning. The checks only test the current HEAD against main.
Fix: before (a), read the new-sha column of `<admin>/logs/HEAD` (already capped and read for detached worktrees), keep only the values that pass `is_sha`, and run `git rev-list --max-count=1 <shas…> --not --branches --tags`. If the output is not empty, keep the worktree. Do this for branch worktrees and detached worktrees. Add a test that commits, detaches back to master, and asserts the worktree is kept. Add a red proof for it.

[major] janitor.rs:389-402, 114, 813-851 — the process scan and the open-window list are captured once per pass but used much later
Scenario: the scan runs before the first item. A drain then takes up to about 60 s at 512 unlinks per 100 ms. During that time the user or QC starts `cargo build` in a second merged worktree, or opens it in a window. That worktree's target is moved aside in the middle of the build, and then `git worktree remove` deletes the checkout under the running process or window. The worktree quiet walk skips `target*` (M8), so nothing else notices the new build. The plan says "a build running there is caught by the process check", and that is not true for any process that starts after the snapshot. The worktree is also deleted while the process uses it.
Fix: take a fresh `procscan` and `open_roots()` immediately before each destructive step: each `remove_item` and each `remove_worktree`. Run (d) as status, then a fresh scan, then remove, with nothing in between. Add a test where the fake `in_use` changes between two calls.

[major] janitor.rs:551-561 (`check_worktree`) — the user's own Claude Code worktrees count as team output
Scenario: `claude --worktree feat` (and agent isolation) creates `.claude/worktrees/feat` on `worktree-feat`. This repo already has `agent-ac23…` on `worktree-agent-…`. Once that work is merged and has been quiet for 2 h, the janitor deletes the user's checkout. Its branch survives, but USER-8 says "never user … worktrees", and the only rule here is the path. The team's own worktrees use `refs/heads/team/*`.
Fix: also require the branch to be `refs/heads/team/` (and `worktree-agent-` if the leader counts agent worktrees as team output). Keep detached worktrees only when that rule is met. The leader decides the prefixes. This costs one check and one test.

[minor] janitor.rs:619 — "tip ≠ base" also passes a branch that was only fast-forwarded (`git merge master` with no commit of its own). Either the 2 h rule or a clean status still guards this. Require a reflog entry whose subject starts with `commit`, the same rule `detached_commit` already uses.

[minor] janitor.rs:937 — `quiet()` ignores `sum.foreign`. A file owned by another uid inside the worktree (tracked and unchanged) is then unlinked by `git worktree remove`. This goes against the DC1 QC note default ("leave them, report Left"). Fix: return Err when `sum.foreign` is set.

[minor] cleanup/mod.rs:478-481 and en.toml / vi.toml `janitor_freed` — a pass that removed only plugin leftovers counts them as items with 0 bytes. The notice then reads "freed 0 B … (1 items removed)". Fix: pass the size and count of plugin leftovers separately, or leave them out of the notice. Add a singular form or rephrase as "items: {count}". The vi text is otherwise correct.

[minor] janitor.rs:139-151 — (c) `team::cleanup_with` holds the team lock exclusively for the `/proc` scan (up to 1.5 s) and then for the unthrottled `remove_tree`, with no stop check, no box and no log plan line before the removal (plan §3). The janitor thread runs at nice 19. A `/team` launch waits only 2 s (`LOCK_WAIT`) before it fails, and before DC2 this lock was taken only at vr-ide start. Fix: skip (c) when less than 3 s remain in the box. Write a plan line before the removal. Consider a longer launch wait.

[minor] janitor_tests.rs:25-55 — the fixture `git` uses the user's global `~/.gitconfig`. A global `core.logAllRefUpdates=false`, `init.templateDir` or `merge.ff=only` makes the tests fail or fake a pass. Fix: set `GIT_CONFIG_GLOBAL=/dev/null` and `HOME=<tmp>`.

[minor] Red proofs — five are present (red1–red5 logs: 2/1/1/2/2 FAILED, then restored). No red proof exists for the process check, the open-window check or the confinement of the admin folder (`admin_dir`). Add one for `used()`, because finding 2 changes that code.

## Checked and accepted
- Worktree removal never uses `--force`. Every git call sets `core.hooksPath=/dev/null`, `core.fsmonitor=false` and `--no-optional-locks`, drops `GIT_*`, uses an absolute git path, closes stdin, runs with cwd = state dir and caps output at 1 MiB.
- `git status` running repo filters (D155): accepted. Filters run only for files whose stat changed, drivers come from the user's own config, and no repo file can define one.
- These cases are kept: a zero-commit worktree, a branch that was never merged, an expired reflog, a detached main worktree (m13), a worktree changed within 2 h (with the admin index and HEAD), a walk over 20k entries, untracked or ignored files (the target alone goes), a target owned by another uid or holding such files (owner checks before the move and the drain checks again), a symlinked QA folder or target, a gitdir that points into `$HOME`, a `.git` file that points out of the repo, and a repo without `.ai-dev-team/`.
- Local roots only (D153): `app.workspace.paths()`. The `place_audit` row is present.
- USER-13: code makes every decision. USER-4: no config or `.git/info/exclude` is written.
- Time and IO: the git wall is min(10 s, box); walks are throttled and stop-aware. The quiet walk is repeated on every pass for merged worktrees that are never removed. That is acceptable at the 20k cap.
- `git_behaves_as_the_janitor_expects` proves the three assumptions about real git (the reflog subject, the order of `worktree list`, and the `--detach` HEAD log).

## Files read
- crates/vr-ide/src/cleanup/janitor.rs: read
- crates/vr-ide/src/cleanup/janitor_tests.rs: read (fixtures and the key tests; the other tests by name)
- crates/vr-ide/src/cleanup/mod.rs: read (diff)
- crates/vr-ide/src/cleanup/fsx.rs: read (diff, plus `aside` and `walk`)
- crates/vr-ide/src/cleanup/tests.rs: read (diff)
- crates/vr-ide/src/i18n/en.toml, vi.toml: read (diff)
- crates/vr-ide/src/place_audit_tests.rs: read (diff)
- Callees: ai/team.rs `cleanup_with`, `TeamLock`; procscan.rs `uses`

## Rule check DC2
| ID | Status | Note |
|---|---|---|
| AC-T12 | pass | test ac_t12…, process, floor and notice tests |
| B2 (plan) | fail | blocker 1: reflog-only commits; major 2: stale process check |
| M8 / m8 / m11 / m12 / m13 | pass | |
| D127 / D129 | fail | major 3: user worktrees count as team output |
| D147–D150 | pass | DC1 procscan reused; an incomplete scan keeps everything |
| D153 | pass | local roots only |
| D155 | pass | filters accepted; (c) via cleanup_with (minor 4) |
| USER-4 | pass | |
| USER-8 | fail | major 3 |
| USER-13 | pass | |
| SEC-C1 | fail | blocker 1, major 2 |
| SEC-C3 / C4 / C6 | pass | |
| SEC-C5 / C8 | pass | |

---

# Round 2: re-check of fix round 1 (725a491, diff 7df58f5..725a491)

## Verdict: APPROVED

All 9 round-1 findings are closed. I found no new path that deletes non-team or unmerged work.

| Round-1 finding | Status | Where |
|---|---|---|
| blocker: commits reached only by the HEAD reflog | closed | `head_log_held` (janitor.rs) runs `rev-list --max-count=1 <every sha in logs/HEAD, both columns> --not --branches --tags`. A missing, odd or over-long log, a git error or any output keeps the worktree. It runs in `check_worktree` and again in (d) after the `head_state` snapshot compare. Test a_commit_left_behind_by_a_detached_head… (red1). |
| major: stale process and window snapshot | closed | `busy()` reads `open_roots` and `procscan` again right before every move aside (the guard is the worktree for its targets and the path itself for QA targets) and right before `worktree remove`. (d) runs HEAD compare → reflog check → status → busy → remove. Tests for a mid-pass build, process and window (red2, red4, red5). |
| major: user Claude Code worktrees | closed (D157) | Only `refs/heads/team/<non-empty>`. Detached worktrees and `worktree-*` worktrees are never removed. Test only_a_worktree_on_a_team_branch… (red3). |
| minor: fast-forward-only branch | closed | `has_own_commit` requires a reflog subject that starts with `commit`. |
| minor: foreign file in the worktree | closed | `quiet()` returns Err on `sum.foreign`. |
| minor: notice "freed 0 B (1 items)" | closed | `janitor_freed` / `janitor_removed` plus `janitor_items_one` / `janitor_items` through `i18n::pick`, with literal keys. The en and vi texts are correct. |
| minor: (c) lock and box | closed (D158) | `team::cleanup_by`: the lock is held only for the scan and the renames aside, bounded by `ASIDE_HOLD` 1750 ms, which is under `LOCK_WAIT` 2 s. It stops on Stop or the deadline, is skipped when less than 3 s remain, and writes a plan line first. Drains run after the lock is released. Asides of foreign-owned items are refused by `fsx::aside` and counted as Left. `cleanup_with` behaves as before at start. |
| minor: fixture git config | closed | `HOME=<tmp>/git-home`, `GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`, `XDG_CONFIG_HOME` and `GIT_*` dropped. |
| minor: missing red proofs | closed | red1 to red6 in qa-artifacts/DC2/fix1/, including the process check (red4), the window check (red5) and `admin_dir` (red6). |

## No red-proof mutation left
I read the whole 7df58f5..725a491 diff of janitor.rs and team.rs. Every hunk is one of the fixes above, and the developer's worktree is clean at 725a491. The guards I checked by line in the final file are all present:
- confinement (`if !confined`, line 614);
- the D157 arm (623);
- merge-base `Ok((1, _)) => Err` (645);
- `base == tip || !made` (706);
- the foreign check in `remove_item` (834) and in `quiet` (1137);
- the `admin_dir` parent check (1093);
- the 2 h `since` / `t > since` lines (1145, 1150).

`busy` has its window line and its process line. `head_log_held` is called at both sites. There are no RED markers.

## Residual note (not a finding)
Per-worktree refs (`refs/worktree/*`, `refs/bisect/*`) are stored in the admin folder and deleted by `worktree remove`. `--branches --tags` does not cover them. Losing a commit this way needs someone to create such a ref by hand inside a `team/*` worktree, so I do not count it as reachable in normal use. If wanted, the fix is cheap: keep the worktree when `git -C <wt> for-each-ref refs/worktree refs/bisect` prints anything.

## Rule check DC2 (round 2)
| ID | Status | Note |
|---|---|---|
| AC-T12 | pass | |
| B2 / M8 / m8 / m11 / m12 / m13 | pass | red1, red2, red4 |
| D127 / D129 / D157 / USER-8 | pass | red3 |
| D147–D150 / D153 | pass | |
| D155 / D158 | pass | |
| USER-4 / USER-13 | pass | |
| SEC-C1 / C3 / C4 / C5 / C6 / C8 | pass | red1, red2, red4, red5, red6 |

## Files read (round 2)
- crates/vr-ide/src/cleanup/janitor.rs: read (diff, plus the guard lines in the final file)
- crates/vr-ide/src/ai/team.rs: read (diff)
- crates/vr-ide/src/cleanup/mod.rs, i18n/en.toml, i18n/vi.toml: read (diff)
- crates/vr-ide/src/cleanup/janitor_tests.rs: read (the fixture `git` and the key new tests; the others by name)
- 04_dev_DC2.md "Fix round 1", decisions D157 and D158; fsx `Expect::of`, `i18n::pick`
