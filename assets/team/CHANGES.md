# vr-team changes

The team content (`assets/team/vr-team/`) ships inside vr-ide. A session runs a read-only copy that vr-ide writes from the build, so a change reaches the team only when it is merged into the main branch, vr-ide is rebuilt and a new team session starts. The monitor (`vr-team:monitor`) never merges: it writes each change in a worktree the leader lands on its own `team-rules/<date>-<slug>` branch, and adds one row below; the user reviews and merges.

## Working on the team content

- All files are written in English.
- New or changed rule: put it in one reference file as a numbered check, register the pack in `vr-team/skills/dev-team/references/rule-packs.md` (ID, applies-when, must-read, verifier), and point to it from other files instead of restating it. Renumbering checks changes rule IDs, so new checks are appended at the end.
- Agents and skills are named `vr-team:<name>` wherever they are invoked (`subagent_type`, workflow `agentType`, "Follow the `vr-team:<skill>` skill").
- Never name the projects the team was used in, or their specific tools, targets or file names, anywhere in the content: rules, examples, scripts and the rows below included. Describe what happened in generic terms ("a monitored run", "a parallel task").
- No hooks except the leader guard in `vr-team/hooks/`, and nothing that installs, updates or downloads anything.
- After any change run `python3 assets/team/check-team.py` and `claude plugin validate assets/team/vr-team`. `monitor-integrate.sh land` runs only the static `claude plugin validate`, never code from the branch it lands: the reviewer of a `team-rules/*` branch runs `check-team.py` and `cargo test --test team_content` before merging.

## Change log

| Date | Change | Target | Reason |
| --- | --- | --- | --- |
| 2026-11-29 | Progress notes are written with `printf` and the text in single quotes instead of an unquoted heredoc (which expanded backticks and `$(...)` in note text); verdict gate item 35: a second `CHANGES_REQUESTED` on the same bypass class means redesign (deny list to allowlist) before another patch round; check-team covers a read-only `grep` naming a forbidden git verb for every agent type | `vr-team/skills/dev-team/SKILL.md`, `references/rule-packs.md` §8, `check-team.py` | A monitor finding garbled a decisions line, and patch rounds on one hole class kept finding new shapes of it |
| 2026-11-29 | Guard: the monitor checks run before the run-root / `leader_guard` return; a monitor writes no `.git` path and no `local.md`; nobody adds a `leader_guard` line and local.md changes only through Edit / Write; the monitor git allowlist reads a `git` folder in a path as a place, not a program; the hotfix marker and leader cache sit in a private 0700 directory; the leader `cd` check ignores stored text. `monitor-integrate.sh`: `land` runs no code from the branch (static check only, the executable checks run on review), its metadata sits in the worktree admin folder and is cross-checked, `permissions` names exact paths | `vr-team/hooks/leader-guard.py`, `references/monitor-integrate.sh`, `check-team.py`, monitor docs | Final security and correctness review of the team content |
| 2026-11-29 | The monitor agent has no shell (`tools` without Bash, `disallowedTools: Bash`): the leader runs `monitor-scan.py` into a scan file and `monitor-integrate.sh start` / `land` / `drop`; the guard confines a monitor Write / Edit to its own `<state>/ai-dev-team/monitor/wt-*` worktree with no link in the path, and resolves every Write / Edit target before the local.md `leader_guard` check | `vr-team/agents/monitor.md`, `vr-team/skills/monitor/`, `vr-team/skills/dev-team/SKILL.md`, `vr-team/hooks/leader-guard.py`, `check-team.py` | A text guard kept missing new ways for an agent with a shell to move git state or switch the guard off (links, cp into a folder, cd then write, scripts) |
