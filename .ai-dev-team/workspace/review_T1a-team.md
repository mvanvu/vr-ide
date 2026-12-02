# Review T1a (team) — APPROVED

Tools: Bash, Read, Write, Skill, SendMessage, SubagentHandback.

## Findings
- blocker: none. major: none.
- minor 1 — SEC-T17 text in 02_threat-model-team.md names `assets/team/IMPORTED_FROM`; the board row and the import use `assets/team/IMPORT` (content correct: source-repo, source-commit f2cfc0f49509828134925b3f50e1c0133874cd5b = source HEAD, date). Fix: align the SEC-T17 wording to `IMPORT` when T6/T7 check it. No code change.
- minor 2 (T1b hand-off, not a finding): check-team.py is an unmodified copy and crashes on the source layout (README.md, scripts/); monitor-checks.md:25/28 read the plugin source CLAUDE.md and plugin.json — T1b.

## Checks
1. Completeness: `diff -r` of skills/, agents/, hooks/ (source minus `__pycache__`) shows every file present (57 files + check-team.py + IMPORT). Exclusions judged: README.md, CLAUDE.md, icon.png, marketplace.json, icon-source.svg, .claude/, .gitattributes, .gitignore. No skill, agent, hook or script reads README.md, icon.png, marketplace.json or icon-source.svg (grep over vr-team: none). CLAUDE.md is read only by the monitor (monitor-checks.md) and by rule-checks.sh for the *project's* CLAUDE.md (BASE-7) — correct to exclude; monitor is T1b. Exclusions acceptable.
2. Rename: I rebuilt the expected tree from the source (perl: `ai-dev-team:`->`vr-team:`, `ai-dev-team leader guard`/`ai-dev-team guard`->`vr-team guard`) and diffed against the import: identical for skills, agents, hooks (hooks.json, leader-guard.py, monitor-scan.py regex included); plugin.json differs only in `"name": "vr-team"`. `ai-dev-team:` count = 0. State names (`.ai-dev-team/`, AI_DEV_TEAM_*, heavy-lock, TEAM_TOOLS, temp names) untouched. monitor-scan.py line 33 regex `(leader guard|vr-team guard)` is correct: matches the renamed guard messages and the old `leader guard` wording.
3. Modes: git ls-tree modes of skills/agents/hooks/LICENSE/NOTICES identical to source (executables kept).
4. IMPORT: correct (see minor 1).
5. LICENSE and THIRD-PARTY-NOTICES.md: byte-identical to source.
6. Secrets/machine paths: grep for tokens/keys/home paths: only generic `/home/<user>` doc text from the source; none machine-specific. check-team.py is byte-identical to source check-plugin.py.

## Files read
All 57 changed files under assets/team compared by full-tree diff against the renamed source (read via diff; every differing line seen: only the plugin.json name line differed from the expected rename). IMPORT: read. check-team.py, LICENSE, THIRD-PARTY-NOTICES.md: identical to source, skipped — byte-identical.

## Rule check T1a
| Rule | Result | Evidence |
|---|---|---|
| BASE | pass | no project files edited by review; commit scoped to assets/team |
| COST | pass | guard via run-heavy per notes |
| AC-T6 | pass | content complete, renamed per D103 |
| SEC-T17 | pass | IMPORT holds source HEAD commit; content verbatim apart from renames (minor 1 wording) |

APPROVED
