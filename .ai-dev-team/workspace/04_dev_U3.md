# U3 Remove the plugin monitor from upstream ai-dev-team
Worktree /home/rainy/DEV/ai-dev-team/.worktrees/u3 (branch team/u3). Nothing staged or committed.

- Removed: `skills/monitor/` (SKILL.md, references/monitor-checks.md), `agents/monitor.md`, `skills/project-profiling/references/monitor-scan.py`, `monitor-integrate.sh`.
- Edited: `skills/dev-team/SKILL.md` (team-table row, Phase 0 `monitor off` item + `monitor` sentence, watchdog "With `monitor: on`..." sentence), `skills/dev-team/references/rule-packs.md` (`MON` row), `skills/project-profiling/SKILL.md` (`monitor:` / `monitor_push:` template lines; `plugin_src:` comment reworded), `skills/project-profiling/references/plugin-src.sh` (`permissions` subcommand and header lines, monitor-integrate comment), `hooks/leader-guard.py` (monitor write-deny, scan-due Stop check, constants, docstring), `scripts/check-plugin.py`, `README.md`, `CLAUDE.md`, `.claude-plugin/plugin.json` (description).
- `plugin-src.sh` kept: Phase 0 `plugin` step still calls `version`, `update`, `auto-update` (dev-team SKILL.md). Only its monitor-only `permissions` subcommand was removed. `resolve`/`set`/`sync` kept (the `plugin_src` local.md field is still read by `version`).
- check-plugin.py: old check 10 (monitor scan-due replay) deleted; new check 17 fails if the removed files exist or any tracked file (except check-plugin.py itself) matches `monitor-scan`, `monitor-integrate`, `ai-dev-team:monitor`, `/ai-dev-team:monitor`, `MON-<n>`, `` `MON` ``.
- CLAUDE.md change-log rows that named the removed things were reworded to generic text (check 1/3 and the new check would otherwise fail); a new row records the removal. The `.claude/memory` notes are untouched (they are about the user monitoring other sessions).
- Version not bumped (leader's call).
- A guard denial on one Bash command (a heredoc-free printf append to CLAUDE.md, flagged as a backtick write to team files) was not worked around; the row was added with the Edit tool.

## Gate
`python3 scripts/check-plugin.py` → `ok: 37 files, 20 rule packs (BASE:54, COST:23, ... RESEARCH:6)` (was 21 packs with MON).

## Remaining `grep -rn -i monitor` hits (full list: qa-artifacts/U3/grep-monitor.txt)
- `Monitor` tool / ScheduleWakeup checkpoint wording in `hooks/leader-guard.py` (83, 1568, 1603-1624), `skills/dev-team/SKILL.md` (106, 123, 138), `agents/developer.md:36`, `rule-packs.md:69`, `resource-budget.md:55,79`: Claude Code's Monitor tool, unrelated.
- `NWPathMonitor` in `pwa-headless-ui/references/{connectivity,mobile-options}.md`; "Monitoring alerts" in `security-review-checklist/references/automated-abuse.md:84`; "monitoring tool" in `rule-packs.md:85`: unrelated words.
- `CLAUDE.md:9`: "Monitor <repo>" = the maintainer watching another session by hand, not the plugin monitor. `CLAUDE.md` change-log rows (41-98): history of fixes "from monitoring live runs" and reworded rows 70-72, 76, 84; row 100: the removal.
- `.claude/memory/*`: feedback about monitoring live runs by hand.
- `scripts/check-plugin.py:619-630`: the new check itself.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE (all) | pass | scope = removal only; BASE-7 no attribution; BASE-11/24 nothing staged or committed (`git status` shows unstaged M/D only); BASE-25 gate run as written, output above |
| BASE-20 | pass | every reference searched (`grep -rn -i monitor`), `plugin-src.sh` kept because Phase 0 uses it |
| COST (all) | pass | no heavy commands, scratch only in qa-artifacts/U3/, nothing left running; COST-8 edits via Edit / perl -pi |
| D118-2 | pass | no monitor file, agent, skill, script, pack or guard branch remains; check 17 enforces it |
| U1-a style | pass | other guard checks, Stop checkpoint check and other packs unchanged; check-plugin ok |

Nothing left running.
