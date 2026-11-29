# vr-team changes

The team content (`assets/team/vr-team/`) ships inside vr-ide. A session runs a read-only copy that vr-ide writes from the build, so a change reaches the team only when it is merged into the main branch, vr-ide is rebuilt and a new team session starts. The monitor (`vr-team:monitor`) never merges: it lands each change on its own `team-rules/<date>-<slug>` branch and adds one row below; the user reviews and merges.

## Working on the team content

- All files are written in English.
- New or changed rule: put it in one reference file as a numbered check, register the pack in `vr-team/skills/dev-team/references/rule-packs.md` (ID, applies-when, must-read, verifier), and point to it from other files instead of restating it. Renumbering checks changes rule IDs, so new checks are appended at the end.
- Agents and skills are named `vr-team:<name>` wherever they are invoked (`subagent_type`, workflow `agentType`, "Follow the `vr-team:<skill>` skill").
- Never name the projects the team was used in, or their specific tools, targets or file names, anywhere in the content: rules, examples, scripts and the rows below included. Describe what happened in generic terms ("a monitored run", "a parallel task").
- No hooks except the leader guard in `vr-team/hooks/`, and nothing that installs, updates or downloads anything.
- After any change run `python3 assets/team/check-team.py` and `claude plugin validate assets/team/vr-team` (`monitor-integrate.sh land` runs both).

## Change log

| Date | Change | Target | Reason |
| --- | --- | --- | --- |
| 2026-11-29 | Progress notes are written with `printf` and the text in single quotes instead of an unquoted heredoc (which expanded backticks and `$(...)` in note text); verdict gate item 35: a second `CHANGES_REQUESTED` on the same bypass class means redesign (deny list to allowlist) before another patch round; check-team covers a read-only `grep` naming a forbidden git verb for every agent type | `vr-team/skills/dev-team/SKILL.md`, `references/rule-packs.md` §8, `check-team.py` | A monitor finding garbled a decisions line, and patch rounds on one hole class kept finding new shapes of it |
