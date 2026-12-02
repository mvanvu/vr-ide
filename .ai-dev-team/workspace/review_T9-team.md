# Review T9 (team) — rename of the state folder to `.vr-team/` (D110)

Verdict: **APPROVED** — 0 blocker, 0 major, 3 minor (+1 pre-existing note, not counted).

Scope: `git -C .claude/worktrees/t9 diff master...HEAD` (commit 38437e1). Run in the worktree:
`python3 assets/team/check-team.py assets/team/vr-team` → `ok: 40 files, 21 rule packs`.
migrate-state probed on scratch repos (staged file deleted on disk, index.lock held, conflicted index entry,
default `.` from a subdir, dangling `.vr-team` link, path with a space).

Checked and clean: leader-guard.py is a pure name swap with the old semantics — `ALLOWED_DIRS` compared by exact
first path component (`.vr-team-x/`, `.vr-teamfoo/` not allowed), `find_root`, `guard_off`, `monitor_on`,
`TEAM_WRITE`, `SCRATCH_PATH`, `QA_ARTIFACTS`, `monitor_write_denied` all swapped, the old name gets no special
treatment. migrate-state: both present → exit 1, nothing moved; old dir a link or a file → exit 1; dangling
new link counts as present; git mv only when `ls-files` lists tracked files; ignored and untracked files move with
the directory (git mv renames the directory as a whole); failures (lock, conflict) exit 2 with nothing moved;
idempotent (second run prints nothing); all paths quoted. Resolve snippet runs it before `mkdir -p "$TEAM_WS"`, and
it is Phase 0 step 1, before the resume reads the board. `AI_DEV_TEAM_*`, the heavy lock, `~/.local/state/ai-dev-team/`,
hotfix/leader cache prefixes unchanged. Remaining `.ai-dev-team` mentions are intentional (migration step, CHANGES,
docs paragraph, product name in comments). Cases 16/17 guard it: 16 fails if the old name returns to the allowlist
or the bash short-circuit, or if `find_root` accepts the old folder; 17 covers git mv / mv / no-git / both / link /
missing dir.

## Findings

1. [minor] `assets/team/vr-team/skills/project-profiling/references/rule-checks.sh:707` — migrate-state stops on
   any tracked file under `.ai-dev-team/` missing on disk.
   Scenario: a team note under `.ai-dev-team/` was deleted and the deletion not yet committed → `git mv` fails with
   `bad source`, exit 2 → the resolve snippet prints "STOP: ask the user … (never merge the two folders)" on every
   run; nothing tells the user the cause is the uncommitted deletion (nothing is lost, the state is consistent).
   Fix: before `git mv`, list `git -C "$repo" ls-files --deleted -- "$old"`; if any, either `git rm --cached -q`
   them first (they are already gone from disk) or print them in the error so the user knows what to commit or
   restore; make the snippet's STOP text not mention merging for exit 2.

2. [minor] `assets/team/vr-team/skills/dev-team/references/team-paths.md:55` — the migration leaves repo-relative
   `.ai-dev-team/…` references behind in committed team files (boards, plans, notes, profile commands) and in
   project config the team wrote (for example an e2e output dir under `.ai-dev-team/workspace/qa-artifacts`).
   Scenario: after the rename, a profile command or config line still writing to `.ai-dev-team/workspace/...`
   recreates the old folder → the next Phase 0 finds both folders and stops every run until the user cleans up;
   resumed agents following old paths in notes find no file. Depends on the project (none in this repo's
   profile) — uncertain how often.
   Fix: after a successful move, migrate-state prints `git grep -l -F '.ai-dev-team/'` hits (team folder and the
   rest of the repo, separately), and step 0 tells the leader to rewrite them once with one `perl -pi` (as step 6
   does for absolute paths), project files through a developer task.

3. [minor] `assets/team/vr-team/skills/project-profiling/references/rule-checks.sh:676` — `worktree-team-files`
   (verdict gate 28) now looks only under `.vr-team`.
   Scenario: a task worktree created before the rename commits a note under `.ai-dev-team/` → the gate says "no
   team file on the branch — ok" and the file rides the branch into the merge.
   Fix: pass both pathspecs (`-- .vr-team .ai-dev-team`) in the two git calls for the transition period.

Pre-existing note (not from this diff, unchanged semantics): `leader-guard.py:808` `bash_denied` returns allowed
for any command that merely contains the substring `.vr-team` (as it did for `.ai-dev-team`), so
`sed -i 's/a/b/' src/a.rs # .vr-team` passes the leader BASH_WRITES check. Worth a separate task if wanted.

## Rule check T9
| Rule | Status | Note |
|---|---|---|
| BASE (reviewer rules) | pass | check-team green (rerun), cargo team_content in notes, cases 16/17 added, no duplicated helper |
| COST | pass | no inline-script project writes; scratch target removed per notes |
| D110 | pass | folder renamed everywhere; never merges two folders; env names and heavy lock kept |
| SEC-T13 | pass | allowlist exactly `('.vr-team', '.claude')`; old name has no pass (case 16) |
| SEC-T18 | pass | monitor write / local.md confinement cases still pass under `.vr-team` |

## Files read
| File | Status |
|---|---|
| assets/team/CHANGES.md | read |
| assets/team/check-team.py | read |
| assets/team/vr-team/agents/monitor.md | read |
| assets/team/vr-team/hooks/leader-guard.py | read |
| assets/team/vr-team/skills/dev-team/SKILL.md | read |
| assets/team/vr-team/skills/dev-team/references/rule-packs.md | read |
| assets/team/vr-team/skills/dev-team/references/team-paths.md | read |
| assets/team/vr-team/skills/implementation/SKILL.md | read |
| assets/team/vr-team/skills/monitor/SKILL.md | read |
| assets/team/vr-team/skills/project-profiling/SKILL.md | read |
| assets/team/vr-team/skills/project-profiling/references/golden-diff.py | read |
| assets/team/vr-team/skills/project-profiling/references/monitor-scan.py | read |
| assets/team/vr-team/skills/project-profiling/references/rule-checks.sh | read |
| assets/team/vr-team/skills/project-profiling/references/run-heavy.sh | read |
| docs/team.md | read |

## Quick pass (commit 3b46410)
Verdict: **APPROVED**, 0 open findings.
- Minor 1 fixed: migrate-state now names tracked files deleted on disk (`ls-files --deleted`), moves nothing and exits 2 with a "commit or restore" hint; the snippet's STOP line points to that message. Scratch probe confirmed; lock and conflict cases still exit 2 with nothing moved.
- Minor 2 fixed in reactive form: when both folders exist, the old folder's files (first 20) and a `git grep -F '.ai-dev-team/'` hint are printed; team-paths §4 step 0 explains it. Stale paths are not listed right after a successful move, but the stop now says why. Accepted.
- Minor 3 fixed: worktree-team-files checks `.vr-team` and `.ai-dev-team` in both the committed and the working list; new check-team case covers both.
- No regression: `python3 assets/team/check-team.py assets/team/vr-team` → ok (40 files, 21 rule packs); the both / link / idempotent / path-with-space behaviour is unchanged.
