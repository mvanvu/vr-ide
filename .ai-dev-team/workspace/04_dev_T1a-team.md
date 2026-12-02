# T1a — import ai-dev-team as plugin vr-team

Tools available: Bash, Read, Write, Edit, Skill, Agent, Artifact, ToolSearch, SubagentHandback (no Rust touched).

## Progress
- copied source f2cfc0f into assets/team/ (worktree team-t1a); renamed per D103; validated; guard run via run-heavy.

## Files (worktree-relative)
- assets/team/vr-team/: 55 files = agents 4, skills 46 (incl. references), hooks 2 (hooks.json, leader-guard.py), .claude-plugin/plugin.json 1, LICENSE, THIRD-PARTY-NOTICES.md
- assets/team/check-team.py (copy of scripts/check-plugin.py, unmodified except none)
- assets/team/IMPORT
- Modes preserved (executable set identical to source; verified by diff). No __pycache__.

## Rename table
| pattern | result |
|---|---|
| `ai-dev-team:` (agent/skill prefix, `/ai-dev-team:dev-team`, `subagent_type`, hotfix note text) | 156 -> 0 (135 `vr-team:` lines-with-matches count in grep -c sum) |
| `ai-dev-team leader guard` / `ai-dev-team guard` message prefix | 20 -> `vr-team guard` (20 occurrences; 0 left) |
| plugin.json `"name"` | `vr-team` |
| hooks.json description prefix | `vr-team guard: ...` |
| monitor-scan.py regex `(leader guard|ai-dev-team guard)` | -> `(leader guard|vr-team guard)` so it still matches the renamed guard messages |
KEPT: 81 `.ai-dev-team` occurrences, `AI_DEV_TEAM_*`, `ai-dev-team-heavy.lock`, `ai-dev-team-hotfix-`/`ai-dev-team-leader-v2-` temp names, `~/.local/state/ai-dev-team/...` (TEAM_TOOLS, monitor state, proposals), leader-guard.py docstring line 1 ("for the ai-dev-team plugin"), `ai-dev-team` references in comments/descriptions of scripts.

## Left out (and why)
- Source CLAUDE.md (plugin change log) and README.md, .claude-plugin/icon.png and marketplace.json, scripts/icon-source.svg, .claude/, .gitattributes, .gitignore: no skill reads README; CLAUDE.md is read only by the monitor (skills/monitor/references/monitor-checks.md line 25, "reads the plugin source's CLAUDE.md") — T1b's concern; marketplace.json is part of the marketplace logic T1b removes.

## Where T1b must act (plugin-src / marketplace / update logic, untouched)
- skills/project-profiling/references/plugin-src.sh (whole file; `ai-dev-team@$m`, marketplace, `.claude-plugin/plugin.json` name check `"name": *"ai-dev-team"` line 42, cache path `*/ai-dev-team/*` line 70)
- skills/project-profiling/references/monitor-integrate.sh (lines 48, 93 `claude plugin details ai-dev-team`)
- skills/monitor/SKILL.md, skills/dev-team/SKILL.md, skills/project-profiling/SKILL.md (plugin-src / update mentions)
- assets/team/check-team.py (see below)

## IMPORT
```
source-repo: ai-dev-team
source-commit: f2cfc0f49509828134925b3f50e1c0133874cd5b
imported: 2026-11-29
```

## Verification
- `grep -rIn 'ai-dev-team:' assets/team/vr-team` -> nothing (0). `.ai-dev-team` still 81.
- hooks.json parses; leader-guard.py compiles.
- `claude plugin validate assets/team/vr-team` -> `✔ Validation passed` (only an informational note about README taken from repo root).
- check-team.py in report mode: crashes immediately, `FileNotFoundError: .../assets/README.md` (it assumes the source repo layout: README.md/scripts/ at root). Expected to need T1b changes; no names report produced.
- Guard (run-heavy, background): `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` — result in qa-artifacts/T1a-team/guard.log (below).

## Rule compliance
BASE: pass (notes, no commits/staging, nothing edited in source repo). COST: pass (guard via run-heavy, no polling). AC-T6: pass (content imported + renamed, validate passes). SEC-T17: pass (no network, no install; source copied verbatim apart from renames; no secrets). BASE-54: pass (scratch in qa-artifacts/T1a-team). Counts: pass 5, n-a 0.

## Guard result
`cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` via run-heavy: exit 0 (Finished dev profile in 1m 17s). Log: .ai-dev-team/workspace/qa-artifacts/T1a-team/guard.log
