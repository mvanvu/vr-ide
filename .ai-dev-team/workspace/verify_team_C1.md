# Verify C1: monitor guard denies paths with a `git` component

Verdict: CONFIRMED, severity major (correctness). The cause is wider than the finding says.

## Target
assets/team/vr-team/hooks/leader-guard.py at master 1e260a8, `_monitor_words_denied` line 1200:
`elif GIT_NAME.search(tok): return True`, with `GIT_NAME = re.compile(r"(?<![\w.-])git(?![\w])")` (line 974).
In `/srv/git/proj`, the `git` sits between `/` and `/`, so the regex matches.

## Reproduction (copy of the guard in the scratchpad; no project file touched)
1. Called `monitor_git_denied` through importlib, agent_type `vr-team:monitor`, PYTHONDONTWRITEBYTECODE=1:

| command (root = R) | R=/srv/git/proj | R=/home/u/git/proj | R=/srv/git-repos/proj | R=/srv/code/proj | R=/srv/my-git/proj |
|---|---|---|---|---|---|
| `export TEAM_BIN=… TEAM_STATE=R/.ai-dev-team …` (brief line) | DENY | DENY | DENY | allow | allow |
| `<export>; $TEAM_BIN/monitor-scan.py R` | DENY | DENY | DENY | allow | allow |
| `python3 $TEAM_BIN/monitor-scan.py R` | DENY | DENY | DENY | allow | allow |
| `<export>; cat $TEAM_WS/02_tasks.md` | DENY | DENY | DENY | allow | allow |
| `sed -n 1,40p R/.ai-dev-team/workspace/02_tasks.md` | DENY | DENY | DENY | allow | allow |
| `<export>; $TEAM_BIN/monitor-integrate.sh land R/.ai-dev-team/wt-x "msg"` | DENY | DENY | DENY | allow | allow |
| `cat R/.ai-dev-team/workspace/02_tasks.md` | allow | allow | allow | allow | allow |
| `git -C R log --oneline -5` | allow | allow | allow | allow | allow |

2. End to end: I fed a full PreToolUse payload (`python3 -I -S <copy> < payload`) with cwd set to a run root at
   `<scratch>/git/p` (with `.ai-dev-team/workspace/02_tasks.md`). The command was the brief export plus `$TEAM_BIN/monitor-scan.py <root>`.
   The guard returned `permissionDecision: deny` with MONITOR_GIT_REASON. The same payload under `<scratch>/code/p`
   produced no output, so the call was allowed.

## Refutation attempts (none hold)
- The export segment is not exempt. `export` is not in MONITOR_DATA, so every `KEY=value` word reaches the
  `GIT_NAME.search` branch. The exemption for `monitor-integrate.sh` covers only its own segment. The export
  segment in front of it is still denied.
- `cat`/`grep` (DATA_SINKS) pass. `sed`, `python3` and the export line do not, and these are what the procedure uses
  (monitor.md lines 14-15, monitor-checks.md lines 12 and 29, dev-team SKILL.md line 98).
- A workaround exists in theory: drop the export, use only literal plugin paths and `.` for the repo. No
  documented procedure says this, and the deny reason talks about git writes. The monitor has no hint about the
  real cause, so it will retry or report blocked. Meanwhile the Stop hook (`monitor_scan_due`) keeps asking for monitor spawns.

## Scope note (wider than reported)
The lookbehind leaves `-` out of the boundary, but the lookahead only rejects `\w`. So `git-repos`, `git.d` and
`git-work` path components are denied too. `my-git` and `.git` are not.

## Severity: major
This is not a security issue: the check fails closed. But with `monitor: on`, the monitor feature does not work
for any project under a `git`/`git-*` directory, and that layout is common (`~/git/…`). The leader is also pushed
into repeated useless monitor spawns.

## Fix
At line 1200, test only command-like positions, not path parts. Example: deny when `GIT_NAME.search` hits
outside a path segment. Strip `KEY=` and require that the match is not followed by `/` and not preceded by `/` with
more path after it. Or check `os.path.basename(tok)` plus the `=`/quote-split pieces of the token, instead of a
substring search over the whole token. Keep denying `G=git`, `$'git'` and `["git","merge"]`. Add regression cases
for `/srv/git/p`, `~/git/p` and `/srv/git-repos/p` in export, sed and python3 calls.
