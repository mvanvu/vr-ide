# Review U3 — APPROVED

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings
[minor] CLAUDE.md:76 — reworded 1.0.46 change-log row reads garbled
Scenario: "...and no the monitor skill agent was spawned for over 40 minutes" (mechanical substitution of `ai-dev-team:monitor`); history meaning is intact but the sentence is broken.
Fix: "and no monitor agent was spawned for over 40 minutes".

[minor] CLAUDE.md:100 / .claude-plugin/plugin.json:3 — new row is 1.0.47 while plugin.json stays 1.0.46
Scenario: Versioning rule bumps once per push; if 1.0.46 is already pushed, the row precedes the bump (fine, bump at push time); if not, the row should join the 1.0.46 row. Confirm at push time.
Fix: bump plugin.json to 1.0.47 right before the push, or merge into the existing row.

[minor] .gitattributes — `CLAUDE.md merge=union` stays but the only CLAUDE.md sentence explaining it (parallel monitors' rows) was removed. Harmless; keep or drop in a later task.

## Files read
.claude-plugin/plugin.json, CLAUDE.md, README.md, hooks/leader-guard.py, scripts/check-plugin.py, skills/dev-team/SKILL.md, skills/dev-team/references/rule-packs.md, skills/project-profiling/SKILL.md, skills/project-profiling/references/plugin-src.sh: read (full diff). Deleted files (agents/monitor.md, skills/monitor/*, monitor-integrate.sh, monitor-scan.py): read as deletions, content not reviewed.

## Checks
- leader-guard.py hunk by hunk: removed only MONITOR_REASON/monitor_write_denied + its main() branch, MONITOR_DUE/MONITOR_SCAN_REASON/monitor_on/monitor_scan_due + the stop_check branch, and docstring text. qc_write_denied, CHECKPOINT_REASON/checkpoint_armed path, and all other denials untouched. `py_compile` ok; no leftover references to removed names.
- plugin-src.sh: only the `permissions` case and its header lines removed (plus a comment reword); `version`, `update`, `auto-update`, `resolve`, `set`, `sync` unchanged; `bash -n` ok; `$state`/`$cfg` still used. No caller of `permissions` remains anywhere in skills/agents/hooks/README (it was called only by the removed monitor skill).
- Dangling-reference grep (monitor-scan|monitor-integrate|ai-dev-team:monitor|MON-n|monitor:|monitor_push) over tracked files: only reworded history rows and the unrelated "Monitor <repo>" manual-workflow line in CLAUDE.md remain.
- `python3 scripts/check-plugin.py` rerun: `ok: 37 files, 20 rule packs`, rc=0. New check 17 guards against the monitor returning.
- Security: change only removes capability (the `permissions` writer to settings.local.json); no new surface.

## Rule check U3
| Rule | Result | Evidence |
|---|---|---|
| D118-2 no monitor file/agent/skill/script/pack/guard branch; callers updated | pass | git status deletions; grep clean; check 17 |
| U1-a style: other behaviour unchanged | pass | leader-guard.py diff hunks are monitor-only |
| BASE-25 gate run as written | pass | check-plugin.py rc=0 |
| Change-log rows keep history meaning | pass (with minor wording defect at CLAUDE.md:76) | rows 42/43/44/46 read |
| plugin-src.sh kept parts work without `permissions` | pass | bash -n, no callers |
| D123 | pass | removal complete |
