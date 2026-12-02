# Review T1b (team) — code + security

Commit d048c4f (worktree .claude/worktrees/team-t1b). Round 0 verdict: **CHANGES_REQUESTED** (1 major). Round 1 verdict: **APPROVED** (see "Round 1 re-check" at the end).

## Files read
- assets/team/CHANGES.md — read
- assets/team/check-team.py — read
- assets/team/vr-team/.claude-plugin/plugin.json — read
- assets/team/vr-team/agents/monitor.md — read
- assets/team/vr-team/hooks/leader-guard.py — read (diff + prompt_check, sed fan-out, shared-tree/AGENT_GIT, monitor_write_denied, main)
- assets/team/vr-team/skills/dev-team/SKILL.md — read (changed hunks)
- assets/team/vr-team/skills/dev-team/references/team-paths.md — read
- assets/team/vr-team/skills/monitor/SKILL.md — read
- assets/team/vr-team/skills/monitor/references/monitor-checks.md — read
- assets/team/vr-team/skills/project-profiling/SKILL.md — read
- assets/team/vr-team/skills/project-profiling/references/monitor-integrate.sh — read
- assets/team/vr-team/skills/project-profiling/references/plugin-src.sh — read (deleted; callers grepped, none left)

Verified myself: check-team.py on a scratch copy with `leader-guard.pre-addendum.py` → 16 problems, exit 1 (§9 harness cases ×10, §13 allow cases ×5, deny text); with the new guard → ok, exit 0. `leader-guard.orig.py` = guard at b82e838. Grep of the tree: no plugin_src / monitor_push / plugin cache / check-plugin left. TEAM_BIN derivation (`<dev-team base>/../project-profiling/references`; Phase 0 `d=$TEAM_BIN/../../..` = `vr-team`, hash = its parent) is correct for `<state>/team/<hash>/vr-team`; team-paths.md says `$CLAUDE_PLUGIN_ROOT` is hooks-only.

## Findings

[major] SEC-T18 proof not met — no guard denial for a monitor `git merge` / `git push` / `git rebase` on the main branch (leader-guard.py:64 AGENT_GIT, :783 monitor_write_denied)
Scenario: an apply-mode monitor that misreads exit 5 ("report, do not retry") runs `git -C <repo> merge team-rules/x` or `git -C <repo> rebase …` itself. AGENT_GIT denies commit/add/reset/branch -D for agents, but not merge, push, rebase, cherry-pick, so it goes through. Unreviewed rules then land on master, which is what SEC-T18 is there to stop. The threat model's proof line names this guard test explicitly. The script itself is clean: no subcommand merges, pushes, resets or writes master or the running copy.
Fix: add a monitor-only (agent_type ending `monitor`) Bash denial for `git … (merge|push|rebase|cherry-pick|update-ref|branch -f)` outside a `$state/wt-*` worktree, plus a §7–11-style case in check-team.py (an apply-mode worktree rebase is done by the script, so allowing it inside the worktree path keeps `land` working). Or have the leader record a D-entry that moves this proof to a named follow-up task and amends SEC-T18. Then the row can be passed.

[minor] leader-guard.py:614/628 — COST-8 scratch allowance can be steered onto project files
Scenario (run against the new guard): each of these returns "allowed":
- `sed -i … /tmp/../<repo>/src/a.rs /tmp/../<repo>/src/b.rs`
- `src/qa-artifacts/../a.rs …`
- `TMPDIR=<repo>/src sed -i … $TMPDIR/a $TMPDIR/b`
- `find /tmp/x src -exec sed -i …`
- `for f in /tmp/a src/*.rs; do sed -i …`
- `git ls-files | xargs sed -i … /tmp/x`

The cause: `_fanout_scratch_only` only checks words that look like paths, so a relative project path or piped input does not count. Low impact, because multi-file `perl -pi` over project files is allowed on purpose.
Fix: `os.path.normpath` before the prefix test and reject `..`; leave out `$TMPDIR` (or require `$TMPDIR` not assigned on the line); in the find/loop/xargs branch, deny when any non-option word other than `{}`/`+`/`;`/the sed script is not scratch, and deny xargs fed by a pipe.

[minor] monitor-integrate.sh:91-92 — the exit-4 "outside assets/team" check covers only the staged diff of the last commit, not `$base..HEAD`
Scenario: a commit made in the worktree by other means (`git cherry-pick`, which AGENT_GIT does not deny) is replayed onto the branch without that check. The branch stays unmerged, so the impact is limited.
Fix: after the rebase, `git -C "$wt" diff --name-only "$base"...HEAD | grep -v '^assets/team/'` → exit 4.

[minor] monitor-integrate.sh:110-118 (`pending`) — lists branches whose `land` failed (exit 3/5, worktree still open) as proposals
Scenario: at the stop point the user is shown a branch whose check-team.py failed and merges it.
Fix: skip branches still checked out in a `$state/wt-*` worktree (`git worktree list --porcelain`), or list them under "unfinished".

[minor] monitor-integrate.sh:120-135 / `land` — monitor-edited code runs without a prompt
Scenario: `land` runs `assets/team/check-team.py` from the worktree. The `Bash(*/monitor-integrate.sh *)` allow rule also matches the worktree's own (editable) copy of the script. Either way, code the monitor wrote runs unattended. This was already true of check-plugin.py; noted, not blocking.
Fix: narrow the allow rule to the `$TEAM_BIN` path the session runs.

[minor] monitor/SKILL.md "on" step 2 / status — `rules_src` is held only in context. After a summary, `status` and the scan briefs have no stored value.
Fix: say "re-run `monitor-integrate.sh source <repo root>` when not known".

Docs and CHANGES.md are coherent: Phase 0, the hand-off, the monitor procedure and the stop point have no dangling plugin steps. HARNESS_PROMPT cannot be used by an agent to start a hotfix, because any harness wrapper matches anywhere in the text (cross-session messages carry the `Another Claude session sent a message` prefix, checked in the transcripts). The only thing a user can dodge is a typed prompt that itself pastes a harness marker, which leaves a hotfix on for at most its 6-hour TTL. Acceptable.

Reviewer note: my probe imported the guard from the worktree and created `assets/team/vr-team/hooks/__pycache__/`. I removed it at once, and `git status` is clean. The folder is not git-ignored under assets/team, so a stray cache there would reach build.rs (worth a `.gitignore` in T3 or T2).

## Rule check T1b
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff only under assets/team/ |
| BASE-2 | pass | D103 names/TEAM_BIN kept; team-rules/* only |
| BASE-3 | pass | seeded reds + my old-guard run (16 problems) |
| BASE-4 | pass | trimmed outputs in notes |
| BASE-9 | pass | slug sanitised; worktree path confined to `$state/wt-*` + team-rules check |
| BASE-16 | pass | permissions moved, not duplicated |
| BASE-20 | pass | plugin-src.sh callers removed |
| BASE-50 | pass | developer; reviewer stray cache removed (above) |
| COST-8 | pass | intent kept; bypass filed minor |
| AC-T5 | pass | team-paths.md:40, Phase 0 path math |
| AC-T6 | pass | check-team §3/§6/§12 seeds exit 1 |
| SEC-T13 | pass | §9 old-name loads inactive; denials `vr-team guard`; §9/§13 red on old guard |
| SEC-T18 | fail | script clean (no merge/push/reset/rebase of main, running copy untouched); guard-test proof missing — major above |

CHANGES_REQUESTED (round 0)

## Round 1 re-check

Scope: `git diff d048c4f` in the T1b worktree (uncommitted). Files read: leader-guard.py, check-team.py, monitor-integrate.sh, monitor/SKILL.md, monitor-checks.md, assets/team/.gitignore (all read). check-team.py on the fixed tree: ok, exit 0. `git check-ignore`: `vr-team/hooks/__pycache__/x.pyc` is ignored by assets/team/.gitignore:2. I ran a scratch probe against `monitor_git_denied` / `sed_fanout_denied` with `dont_write_bytecode`; the tree stays clean.

Earlier findings:
- **SEC-T18 (major): fixed.**
  - Always denied for a monitor agent: `push`, `update-ref`, `branch -f/-d/-D/-m/-M/-c/-C`, and a ref-writing `fetch a:b`.
  - Allowed only inside the monitor's own `wt-*` worktree: `merge`, `rebase`, `cherry-pick`, `pull`, `am`, `revert`, `reset --hard/--merge/--keep`. AGENT_GIT still denies every `reset`, `commit` and `update-ref` for agents.
  - How the directory is resolved: cwd, then each `cd`, then each `-C`, then realpath. A `wt-evil` symlink into the repo is denied, and so is `-C <wt>/../../..`. `$VAR`, `--git-dir` and `--work-tree` count as unknown and are denied. `bash -c '…'` and `eval '…'` are denied.
  - Tested: check-team §14 covers it, including a run through the real hook. I confirmed the direct mistake paths are denied (`git merge` / `push` / `rebase` / `cherry-pick` in the repo, `cd <repo>; git merge`). A rebase with `master` as its branch argument inside the worktree is refused by git itself ("already used by worktree"; scratch repo).
- **COST-8 (minor): fixed.** These are now all denied: `/tmp/..`, `src/qa-artifacts/..`, a `TMPDIR=` set on the line, `find /tmp/x src`, a loop mixing /tmp and `src`, xargs, `VAR=x sed`, `env sed`, `command sed`, a stray file word in `-exec`, a stray file in the loop body. Real scratch paths (/tmp files, team qa-artifacts) stay allowed.
- **`land` checks base..HEAD: fixed.** After the rebase, any commit on the branch that touches a file outside assets/team/ gives exit 4, and an empty branch gives exit 2.
- **`pending`: fixed.** It lists a branch only while its tip equals `refs/team-rules-landed/<slug>`. Only `land` writes that ref, after the checks pass (the monitor itself cannot `update-ref`), and `drop` deletes it.
- **`rules_src`: fixed.** The skill says to re-run `monitor-integrate.sh source <repo root>` whenever the value is not in context (status, scan and apply briefs, after a summary).

Remaining hardening, all minor. Each needs a deliberate workaround, not a mistake; the guard's own text forbids reaching a denied effect another way:
1. [minor] leader-guard.py `_git_dir_of` / `monitor_git_denied` — git calls aimed at the repo by other means slip past the guard. Allowed now:
   - `GIT_DIR=<repo>/.git GIT_WORK_TREE=<repo> git merge …` from the worktree, or `export GIT_DIR=…; git merge …`. This is the environment form of the `--git-dir` the fix denies.
   - `pushd <repo> && git merge …`.
   - `git -c alias.mg=merge mg …` and `g\it merge …`.
   - `git symbolic-ref HEAD refs/heads/master && git merge --ff-only team-rules/x` inside the worktree. In a scratch repo this moved `master` while it was checked out in the main worktree.
   - `git worktree add -f <state>/wt-x master`, followed by a merge there.

   Fix: treat a command that sets `GIT_DIR`, `GIT_WORK_TREE` or `GIT_COMMON_DIR`, or contains `pushd`, as unknown. Always deny `symbolic-ref` (writing), `worktree add|move` and `-c alias.` for the monitor. Optionally, for a worktree-local verb also require that the worktree's HEAD file reads `ref: refs/heads/team-rules/`.
2. [minor] leader-guard.py `sed_fanout_denied` — misses two shapes:
   - The token branch skips every line that matches SED_FANOUT, so `find /tmp/x -exec sed -i … {} + ; sed -i … src/a.rs src/b.rs` is allowed: its second segment is never checked. This gap was already there in round 0.
   - `/usr/bin/env sed -i … src/a src/b` is allowed, because only a bare `env` is stripped.

   Fix: in the token branch, check every sed segment even on a line that matches SED_FANOUT, and compare with `os.path.basename(segment[0]) in ('env', 'command')`.
3. Kept as P3 per the leader: `land` runs the worktree's own check-team.py, and the allow rule matches the worktree's copy of the script.

| Rule | Status | Evidence |
|---|---|---|
| SEC-T18 | pass | monitor_git_denied plus check-team §14 (17 deny / 8 allow / hook runs); script clean; residual evasions are minor 1 |
| COST-8 | pass | §13 bypass cases denied; minor 2 left |
| SEC-T13 | pass | §9 unchanged and green |
| AC-T5, AC-T6 | pass | unchanged; checker green |
| BASE-3 | pass | notes: new tests red on pre-fix1 guard and script (14 problems; 4 mi-test FAILs) |

APPROVED
