# Review T8 — CHANGES_REQUESTED (2 major, 3 minor)

Files read: all 7 diff files (CHANGES.md, check-team.py, SKILL.md, resource-budget.md, rule-packs.md, rule-checks.sh, run-heavy.sh). Static review only; a scratch repro was blocked by the guard.

## Findings
1. MAJOR (USER-9) SKILL.md:110 (Unattended runs, first paragraph) still says "when the user types in the session, `away` ends (rewrite the line to `presence: present (user typed, <time>)`)". That contradicts the new "Away stays" paragraph at line 122. The check-team.py section 13 only greps one old phrase, so it misses this. Fix: delete the "typing ends away" sentence and the `present (user typed)` form; keep the held-item / hand-off answer clause only if it no longer implies a flip. Add a check-team assertion for "user types in the session" / "user typed".
2. MAJOR rule-checks.sh disk_worktree (~L577, L599, L610): a merged worktree is listed for `git worktree remove --force` when it has no uncommitted TRACKED changes (`--untracked-files=no`). Untracked non-ignored files (new source or notes not yet added) and ignored non-build files are destroyed. A fresh detached worktree under `.claude/worktrees` at the current HEAD (an agent just started, files not yet committed or tracked) is always "merged" and is listed as `detached worktree ... remove --force`. It has no lock and no age check, which breaks "untracked non-build files" and "just-created". Fix: skip when `git status --porcelain --untracked-files=normal` (excluding ignored) is non-empty; for detached scratch worktrees also require no file modified in the last ~5 min (as `disk_scratch_targets` does) or a lock/pid check.
3. MINOR rule-checks.sh: the removal commands wrap paths and branch names in single quotes. A path or branch containing `'` breaks the quoting and runs as shell. Spaces are fine. Use `printf '%q'`.
4. MINOR rule-checks.sh L591: the ignored-dir branch lists any ignored directory >=100 MB (for example `data/`, `.venv`, a local DB dir), not only build output or target dirs, and the printed `rm -rf` is unconditional. Restrict to a known build-dir list (target, node_modules, build, dist, .dart_tool, .gradle, ...) or those the profile names.
5. MINOR df parsing: run-heavy.sh and `disk_check` use `$(( $(df -Pk ... | awk ...) / 1048576 ))`. If df fails or prints nothing, the expression becomes `$(( / 1048576 ))`, a bash syntax error that aborts the script. In run-heavy that is a non-75 abort of every heavy command. Default the value (`${kb:-0}`) or skip the floor when df gives nothing. `-P` makes the parsing locale-safe, which is fine.

## Checked, no finding
- Locked-by-live-pid handling: a lock with no pid or a live pid is skipped; a stale pid gets an `unlock &&` prefix.
- Unmerged branches are skipped via `merge-base --is-ancestor`. A branch with a single reflog entry (just created) is not removed whole.
- `disk` stays inside the repo's worktrees and the scratchpad. It rejects a scratchpad that is `/`, the repo or a parent of the repo. The scratchpad targets have the 5-minute mtime guard.
- run-heavy: the floor runs before the slot is taken and prints one stderr line. It exits 75, and `--status` is exempt. The `_FOR_TEST` name is clearly test-only. The lock and `.owner` format are untouched.
- Disk is checked at Phase 0 (the checklist includes `disk ✓`), at every checkpoint and after each merge (COST-22 text, SKILL.md, rule-packs).
- Only line 122 flips presence back, via the phrase list. The accented forms ("ngưng treo máy", "tôi quay lại", "tôi ở máy") appear only as ASCII-folded text. This is acceptable, but add the accented spellings so an exact match is not needed.

## Rule check T8
| Rule | Result | Evidence |
|---|---|---|
| USER-8 | fail | finding 2 (an in-use or untracked-file worktree can be listed) |
| USER-9 | fail | finding 1 (SKILL.md:110 contradicts) |
| COST-22 | pass | Phase 0, checkpoints and merges are covered |

## Round 1 — APPROVED
Files read: SKILL.md, rule-checks.sh, run-heavy.sh and check-team.py from the fix commit 967a2b0. `check-team.py` run: ok.
- Major 1 fixed: the "typing ends away" sentence is gone from the Unattended runs paragraph. SKILL.md now states one rule, and the accented phrases are added.
- Major 2 fixed: the printed commands no longer use `--force`, so git refuses to remove a dirty worktree. Worktrees with untracked (non-ignored) files or any change are skipped. So are worktrees whose HEAD or index changed in the last 30 minutes, which covers a task that has just started.
- Minor 3 fixed: paths and branch names go through `printf '%q'`.
- Minor 4 fixed: ignored dirs are limited to target, target-*, dist and build.
- Minor 5 fixed: both df parses skip or report "unknown" when df gives no number.
- Nothing new that blocks. A remaining nit: ignored non-build files in a merged worktree, such as a local `.env`, go with the worktree on a plain `worktree remove`. That is acceptable for a merged branch.
