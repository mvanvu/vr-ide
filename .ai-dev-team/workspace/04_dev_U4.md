# U4 Leader-side native monitor text
- read tasks, SKILL, plan-p3; tools.rs defines no monitor_status yet (M5b queued); names taken from plan AC-M6 and mon_model.rs (monitor_ack)
- edits done in worktree /home/rainy/DEV/ai-dev-team/.worktrees/u4: skills/dev-team/SKILL.md (Native tools item 6, watchdog line, 2 bang rewrites), CLAUDE.md (row 1.0.46 fix, merge=union clause, U4 row), .claude-plugin/plugin.json 1.0.47 (marketplace.json carries only 1.0.0 metadata version, left)
- check-plugin.py: first run failed on a required phrase 'calls `agent_status` and `next_ready`' (I had reworded it); restored phrase, rerun passed: ok: 37 files, 20 rule packs
- backup copies: qa-artifacts/U4/
- notes-table gate: first table was per pack; rewritten per rule ID

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-7 | pass | git diff --stat in the worktree: 3 files only (SKILL.md, CLAUDE.md, plugin.json) |
| BASE-11 | pass | no commit or push; git status shows unstaged modifications only |
| BASE-15 | pass | started no process |
| BASE-16 | pass | extended the existing Native tools list and watchdog line of dev-team/SKILL.md; no new file |
| BASE-17 | pass | no SDK or tool installed |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | notes created first, one progress line per step |
| BASE-24 | pass | nothing staged or committed (git status shows ' M' only) |
| BASE-25 | pass | `python3 scripts/check-plugin.py` run as written: ok: 37 files, 20 rule packs |
| BASE-51 | pass | backup copies in qa-artifacts/U4/ before edits; no mutation experiments on project files |
| COST-8 | pass | edits through the Edit tool, one pass per file; one printf append of a change-log row |
| COST-9 | pass | nothing left running; no servers or watchers started |
| D118-2 | pass | SKILL.md Native tools item 6: the monitor stays in vr-ide, the leader only answers monitor_status |
| D119-7 | pass | text gated on AI_DEV_TEAM_NATIVE=1; prose path unchanged (check-plugin.py ok) |
| USER-13 | pass | item 6: vr-ide routes non-none effects to the user; the leader only judges run-fix text and acks |

n-a: BASE-1, BASE-2, BASE-3, BASE-4, BASE-5, BASE-6, BASE-8, BASE-9, BASE-10, BASE-12, BASE-13, BASE-14, BASE-20, BASE-21, BASE-22, BASE-23, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-37, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-54 (skill text change: no code, tests, UI, dependencies or removals) · COST-1, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23 (no heavy commands, builds, worktrees or long runs)

## Fix round 1
- fixed (1) item numbering: Stalled rows is now item 7, Monitor stays item 6; the watchdog line names it as item 6 "Monitor"
- fixed (2) Monitor item: one sentence that a `landed: <id> <rule>` line from monitor_status is a rule change applied by hand from now in this run, ranked like an override
- gate: check-plugin.py rerun (output in report); per-ID Rule compliance table above unchanged and still valid (no rule evidence touched)
