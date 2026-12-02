# Spec — ai-dev-team built into vr-ide (D100), phase 1

has_ui: yes (one command, notices; no new screen in P1)
security_sensitive: yes (vr-ide writes executable hook and script files to disk and hands them to Claude sessions)
Decisions: D100, D101, D103 (removal from all three Claude configs as task T7; state names kept; monitor commits to team-rules/* branches; hash-named copy). Plan: 02_plan-team.md. Threat model: 02_threat-model-team.md (SEC-T*).

## Goal
The user runs the dev team from vr-ide without installing the `ai-dev-team` Claude Code plugin, on every vr-ide AI account, and the team keeps working after an account switch or a session restore. P1 moves the team content into the vr-ide repo and launches it from vr-ide; P2 (native orchestration) and P3 (native monitor) are planned after P1 lands.

## Scope — P1
1. The plugin's content (agents, skills with references, hooks, scripts) lives in the vr-ide repo under `assets/team/vr-team/` as a plugin named `vr-team`; agent and skill names use the `vr-team:` prefix; only the plugin name, the agent/skill prefix, the guard message prefix, the plugin-cache path and plugin-src/update logic change; the project-state names (`.ai-dev-team/`, `AI_DEV_TEAM_*`, heavy-lock path, TEAM_TOOLS) stay (D103); the monitor lands rule changes on `team-rules/*` branches of the vr-ide repo, never merging them itself.
2. vr-ide embeds that tree in its binary and writes it once to `<state_dir>/team/<content hash>/vr-team/` (read-only after the write: dirs 0500, files 0400, scripts 0500), atomically; a dir that fails verification is moved aside and a fresh copy written, never edited in place (SEC-T3).
3. A command "AI: Start Team" (palette, `/team`) opens a Claude session tab on the chosen account in the current workspace with `--plugin-dir <state>/team/<content hash>/vr-team` and a first prompt `/vr-team:dev-team` passed as the last argv word, only when a new conversation starts; the team kind (never a path) is kept through account switch, restore, Enter-restart and fallback-to-new, and a fresh restart or a fallback to a new conversation passes the first prompt again; ordinary AI sessions are unchanged.
4. A build-time test checks the embedded tree (port of `scripts/check-plugin.py`: frontmatter, names, prefixes, rule IDs, no reference to the old plugin name or cache path).
5. Docs: README section and `docs/team.md` (how to start the team, where the files live, how rule changes will flow in P3).
6. Task T7 after QC: the `ai-dev-team` plugin is uninstalled from ~/.claude, mvanvu and vufixecom (D101, D103), with preconditions and rollback; the source repo `/home/rainy/DEV/ai-dev-team` is kept.

## Out of scope (P2, P3)
Native board, scheduler, worktrees, merges, gates, watchdog, team-wide account switch, board and agent panels (P2); native monitor with approve-in-panel rule changes (P3). Codex as team member (P2 at the earliest).

## Acceptance criteria
- AC-T1: with no `ai-dev-team` plugin installed for the account, "AI: Start Team" in a scratch git repo starts a Claude session whose `/vr-team:dev-team` skill, `vr-team:*` agents and the guard hook are loaded (proved by the hook denying a guarded command and an agent spawn by name).
- AC-T2: the same works on a second vr-ide account (its own CLAUDE_CONFIG_DIR) without any per-account install.
- AC-T3: after an automatic account switch (A2 flow), a session restore, an Enter-restart or a fallback-to-new, the resumed team session still has `--plugin-dir` (proved from the process argv and a skill call).
- AC-T4: the written copy is read-only (dirs 0500, files 0400, scripts 0500), owned by the user, matches the embedded content; a copy with a modified, missing or extra file is moved aside and rewritten; a symlink at any level, a dir owned by another user or group/other-writable `<state_dir>/team` is refused (team does not start) — one notice each.
- AC-T5: `$TEAM_BIN` resolves to the written copy; `run-heavy.sh --status` and `rule-checks.sh guard-line` run from it.
- AC-T6: the embedded-content test fails on a stale `ai-dev-team:` prefix, a missing frontmatter field or a reference to `~/.claude/plugins/cache`.
- AC-T7: ordinary (non-team) AI sessions get no `--plugin-dir` and behave as before.
- AC-T8: README/docs describe start, location and update flow; no reference to installing a plugin.

## Edge cases
- vr-ide upgraded or another build running while a team session runs: each build has its own hash dir; an old dir is removed only at a vr-ide start and only when no running process passes it in `--plugin-dir` (SEC-T7); a new team session uses its own build's dir.
- State dir on a read-only or full disk: one notice, the team does not start, ordinary sessions still work.
- The old `ai-dev-team` plugin still installed: both would load (duplicate skills, doubled hooks); P1 does not read account folders (SEC-16), so vr-ide shows no detection — D101 removes the plugin; docs say to remove it.

## Non-functional
- No network access; no write outside `<state_dir>/team/` and the workspace the team works in.
- Startup cost: the copy is written once per content hash (verification only on later starts).
- Claude CLI pinned behaviour (2.1.332): `--plugin-dir` is per session and does not install anything.
