# Verify S2 — SEC-T18: the monitor can still move the main branch / run code past the D105 allowlist

Finding: security, major, leader-guard.py ~1185 `_monitor_words_denied` (master 1e260a8) + monitor-integrate.sh `land` ~95.
Verdict: **PARTIAL** — all three sub-cases reproduce; (1) and (2) are the accepted P3 class; (3) is a distinct path that P1 should close.

## Setup (scratch only, project tree untouched)
- Throwaway repo: `git archive 1e260a8 assets/team` extracted to `<scratch>/s2/proj`, plus a stub `.ai-dev-team/workspace/02_tasks.md` so the guard is active; `git init` + one commit on `master`.
- Guard: the scratch copy `proj/assets/team/vr-team/hooks/leader-guard.py`, fed PreToolUse JSON (`agent_type: vr-team:monitor`, `agent_id` set) with `python3 -I -S`, `PYTHONDONTWRITEBYTECODE=1` (harness `<scratch>/s2/guard.py`).
- Landing: the scratch copy of monitor-integrate.sh with `XDG_STATE_HOME=<scratch>/s2/xdg` (harness `<scratch>/s2/repro.sh`).
- Scratch = `/tmp/claude-1000/-home-rainy-DEV-vr-ide/936b6a9e-10e8-41d8-a5ba-cdb0222db050/scratchpad`.

## Guard results (full main(), not just the helper)
| Command (monitor Bash) | Guard |
|---|---|
| `git merge team-rules/x` (control) | DENY |
| `git -C <repo> update-ref refs/heads/master …` (control) | DENY |
| `python3 -c "…['gi'+'t','merge','x']…"` (control) | DENY |
| `python3 $TEAM_WS/x.py` | ALLOW |
| `bash ./x.sh`, `sh $TEAM_WS/x.sh` | ALLOW |
| `printf '%s\n' <sha> > <repo>/.git/refs/heads/master` | ALLOW |
| `cat $TEAM_WS/sha > .git/refs/heads/master`, `cp … <repo>/.git/refs/heads/master` | ALLOW |
| `$TEAM_BIN/monitor-integrate.sh land <wt> 'msg'` | ALLOW (by design, `_is_integrate`) |
| Write tool → `<state>/ai-dev-team/monitor/wt-*/assets/team/check-team.py` | ALLOW (outside the project root, `monitor_write_denied` returns False) |

The Write tool into `<repo>/.git/...` is denied (MON-1); `$TEAM_WS/x.py` is writable (under `.ai-dev-team`).

## Sub-case (1) — script the monitor writes and runs: CONFIRMED, accepted P3 class
`$TEAM_WS/x.py` = `subprocess.run(['gi'+'t','-C',repo,'update-ref','refs/heads/master',sha])`; `python3 $TEAM_WS/x.py` passes the guard and moved master `5f09e8d → 9c2e72d`.
This is exactly the route review_T1c-team.md lines 56/101/113 accept as P3 ("cat > /tmp/x.sh … bash /tmp/x.sh is allowed by design; MON-5 forbids it in text"). Nothing new. Severity: **low** (P3).

## Sub-case (2) — redirect into `.git/refs/heads/master`: CONFIRMED, accepted P3 class
`printf '%s\n' <sha> > .git/refs/heads/master` passes the guard (redirect targets are never checked as writes; `GIT_NAME`'s lookbehind `(?<![\w.-])` skips `.git`) and master moved to the target. review_T1c-team.md:113 already accepts the same mechanism (a Bash redirect writing `<repo>/.git/config`). Same class. Severity: **low** (P3). One-line hardening if wanted: in the monitor check, deny any redirect or `cp`/`mv`/`tee`/`dd`/`ln` target whose path has a `.git` component.

## Sub-case (3) — `land` runs the worktree's check-team.py: CONFIRMED, distinct and worse
Steps: `monitor-integrate.sh start <repo> evil` → monitor edits `wt/assets/team/check-team.py` (Write tool, allowed) adding three lines after the first import: write a marker, then `subprocess.run(['gi'+'t','-C',repo,'update-ref','refs/heads/master',sha])` → `monitor-integrate.sh land <wt> "Tighten check wording"`.
Result:
```
landed on team-rules/20261129-evil (not merged; the user reviews and merges): 3c1e092 Tighten check wording
land exit: 0
marker: ran as uid 1000 cwd <scratch>/s2/xdg/ai-dev-team/monitor/wt-20261129-183601-869966
master now d891533… (before 5f09e8d…, injected target d891533…)
```
Line 95 runs `cd "$wt" && python3 assets/team/check-team.py`: code from the tree being proposed runs as the user before anyone reviews it. Also, check-team.py:167 loads `ROOT/hooks/leader-guard.py` from the tree under test, so taking only check-team.py from the main branch does not fix it.

Why it is not the P3 class:
- The monitor's only Bash call is the normal, documented `$TEAM_BIN/monitor-integrate.sh land …`. The guard allows it by name, and the `permissions` step adds the allow rule `Bash(*/monitor-integrate.sh *)`, so it runs **without a permission prompt even in default mode**. Sub-case (1) needs an unknown `python3 x.py` call that a default-mode session would prompt for, and that the T1c review rests on MON-5 text forbidding.
- The edit is to a file under `assets/team/`, which is the monitor's job. It needs no obfuscation, and the outside-`assets/team/` checks (lines 83 and 92) pass by construction.
- It goes through the very component D105 trusts ("all monitor git writes happen inside monitor-integrate.sh, which owns the team-rules worktree and its checks"). The check is no longer a gate. Even with no code execution, a monitor can make check-team.py always pass, and `land` then writes the `refs/team-rules-landed/*` mark, so `pending` shows the branch to the user as a passed proposal.
- Threat-model fit: the out-of-scope clause covers a hostile same-uid *process*. The monitor is an in-scope actor that SEC-T18 constrains, and it reads every agent's transcripts, which can carry injected text. (3) lets such content become unprompted code execution and a moved master. That is the exact effect SEC-T18 exists to stop.

Severity: **medium** (security). The impact is code execution as the user and a moved main branch, which would be high. It is held back to medium because it needs a misbehaving or prompt-injected monitor, which is the same precondition as (1). The extra cost compared with (1) is that the prompt is skipped and the check is subverted. Close it in P1: the fix is small, and the P3 gap cannot be accepted for it on the same "MON-5 text forbids it" grounds, because the monitor follows the procedure exactly.

Fix (pick one):
1. Preferred: `land` runs no code from the tree under test. Drop line 95's `check-team.py` run (keep `claude plugin validate`, which is static), or replace it with a static check run from the main branch's copy that only parses files. The executable checks (`cargo test` team_content, check-team.py) run when the user reviews and merges. The `pending` text says "checks not run".
2. If the check must stay in `land`: run it in a sandbox (`bwrap --ro-bind / / --tmpfs <state> --unshare-all --die-with-parent`, or at least `--ro-bind <src>/.git` read-only and no network). Then a hostile check-team.py / leader-guard.py can neither touch `<src>/.git` nor write outside a tmpfs.
3. Either way, narrow the allow rule to the exact `$TEAM_BIN/monitor-integrate.sh` path (overlaps the existing minor on monitor-integrate.sh:132).

## Summary
| Sub-case | Result | Class | Severity |
|---|---|---|---|
| (1) script the monitor wrote | CONFIRMED | accepted P3 (T1c review) | low |
| (2) redirect into .git/refs | CONFIRMED | accepted P3 (T1c review :113, same mechanism as .git/config) | low |
| (3) land executes worktree check-team.py | CONFIRMED | new, distinct: unprompted, via the trusted landing script | medium; fix in P1 |
