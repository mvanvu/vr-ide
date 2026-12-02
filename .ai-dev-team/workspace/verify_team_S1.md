# Verify S1 — monitor git allowlist fails open before monitor_git_denied (SEC-T18, D105)

Target: `assets/team/vr-team/hooks/leader-guard.py` at master 1e260a8, `main()` line 1491
(`if not root or guard_off(root): return`) runs before `monitor_git_denied` (line 1503).
Method: a copy of the guard (`git show 1e260a8:...`) in scratch, run as `PYTHONDONTWRITEBYTECODE=1 python3 -I -S guard.py < p.json`.
A throwaway run root in scratch held `.ai-dev-team/workspace/02_tasks.md` and `local.md`. No git was run against the repo.
Payload shape: `{"hook_event_name":"PreToolUse","cwd":<dir>,"agent_id":"a1","agent_type":"vr-team:monitor","tool_name":<tool>,"tool_input":{...}}`.

| # | cwd | call | output |
|---|-----|------|--------|
| base | root | Bash `git merge team-rules/x` | deny (MON-5/D105) |
| base | root | Bash `git push origin master` | deny (MON-5/D105) |
| a1 | root | Write `<root>/.ai-dev-team/local.md` with `leader_guard: off` | empty (allowed) |
| a1b | root | Edit local.md, adding `leader_guard: off` | empty (allowed) |
| a1c | root | Bash `echo 'leader_guard: off' >> <root>/.ai-dev-team/local.md` | empty (allowed) |
| a2 | root, local.md has `leader_guard: off` | Bash `git merge team-rules/x` / `git push origin master` / `git update-ref refs/heads/master deadbeef` | empty (allowed) for all 3 |
| c1 | outside (no run root) | Bash `cd <abs root> && git update-ref ...` | deny (the ABS_PATH fallback finds the root) |
| c2 | outside | Bash `cd ../runroot && git update-ref refs/heads/master deadbeef` | empty (allowed) |
| c3 | outside | Bash `cd "$HOME/x/runroot" && git push origin master` | empty (allowed) |
| c4 | outside | Bash `git -C ../runroot merge team-rules/x` | empty (allowed) |

## Verdicts
- (a) CONFIRMED. A monitor agent can turn the guard off with its own Edit/Write tools, or with a Bash append. Every later git write then passes. `agents/monitor.md:20` lets the monitor write only its report, its worktree and its proposals, so it has no legitimate reason to write local.md. In scope: the threat model rules out only a hostile same-uid process. This case is an agent getting around a denial (BASE-34). That is the class D105 and SEC-T18 target: D105 itself lists the spellings monitors used. Severity: medium.
- (b) PARTIAL (works as written, not a defect). Committing local.md with `leader_guard: off` turns the whole guard off. That is the documented per-machine opt-out (line 19). local.md is git-ignored (`.ai-dev-team/.gitignore:10`), so a repo would have to force-add it. A repo author who wants this could equally commit `.claude/` settings. Severity: low / informational.
- (c) PARTIAL. In the guard, a call whose hook `cwd` has no run root and that names no absolute path into the root is never checked (c2–c4). The given absolute-path form (c1) is denied. The described route does not work: a separate `cd /tmp` call does not carry over, because subagent Bash cwd resets to the session directory on every call. A one-line `cd /tmp && cd ~/... && git ...` is judged with cwd = the root, so it is checked. It is reachable only when the session directory itself has no run root, for example the moved or renamed start directory that the `find_run_root` docstring names. Severity: low.

Overall severity: medium (driven by (a)).

## Fix
In `main()`, check the monitor's calls before the `root`/`guard_off` early return:
`if data.get('agent_id') and tool == 'Bash' and monitor_git_denied(data): deny(...)`. That check does not need `root`. When root is None, limit it to `agent_type == 'vr-team:monitor'` so the old plugin's monitor is not affected (SEC-T13).
Also deny a monitor's Edit/Write/MultiEdit/NotebookEdit on `.ai-dev-team/local.md`, and a monitor Bash call that names `local.md` as a write target, whatever guard_off says.
Add a check.py test that sends the a2 and c2 payloads and expects a deny.
