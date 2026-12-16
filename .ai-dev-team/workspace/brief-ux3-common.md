# Common brief lines — board 02_tasks-ux3.md (developers)

1. Put this in front of every command that uses these paths (each tool call is a new shell):
   `export TEAM_BIN=/home/vu-dev/.local/state/ai-dev-team/accounts/mvanvu/plugins/cache/mvanvu/ai-dev-team/1.0.92/skills/project-profiling/references TEAM_STATE=/home/vu-dev/DEV/vr-ide/.ai-dev-team TEAM_WS=/home/vu-dev/DEV/vr-ide/.ai-dev-team/workspace TEAM_TOOLS=/home/vu-dev/.local/state/ai-dev-team/tools`
10. Fixed lines:
   - Run `$TEAM_BIN` scripts; never read, list or open them or any path under the state or accounts folders.
   - Builds, binaries, logs and scratch output go only in `$TEAM_WS/qa-artifacts/<task>/` (point CARGO_TARGET_DIR there, CARGO_PROFILE_DEV_DEBUG=0); remove only that folder (BASE-54).
   - No faked User-Agent, no unofficial endpoints (BASE-34).
   - Before a red-proof mutation, debug line or other experiment, copy the file to `$TEAM_WS/qa-artifacts/<task>/`; undo it with `cp` back and `cmp` before hand-back (BASE-51).
   - Run formatters only on the files you changed (BASE-38); regenerate snapshots once, after the code is final (COST-15).
   - Work only inside your worktree (given below); never touch the main tree /home/vu-dev/DEV/vr-ide except your notes file in $TEAM_WS. Do not commit; the leader commits your named files. The `dist` symlink in the worktree is not yours: never stage or commit it.
   - Build mode batch (CLAUDE.md, USER-20 amended): write code and tests; you may run at most ONE queued compile check `$TEAM_BIN/run-heavy.sh cargo check -p <crate> --all-targets` (plus `cargo test -p vr-ide <filter>` for the related tests only if the check passes and time allows, through run-heavy). The full suite, snapshot acceptance and clippy run once at the batch gate. List every snapshot your change will alter in your notes (by name) — do not hand-edit .snap files unless you are sure of the exact new text.
   - Long commands run as background tasks; then end your turn (BASE-14). Stop only your own background tasks; never pkill/killall (BASE-15).
   - Code comments in English; no comment that narrates bug history. No AI attribution anywhere. Never name the user's other projects, hosts, accounts or company in any file (USER-21).
9. Report: task notes at `$TEAM_WS/04_dev_<ID>.md` with: what changed (files), tests added (names), red proof (test name failing before the fix, by reasoning or a run), snapshots expected to change, `## Self-review`, and `## Rule compliance` per `ai-dev-team:dev-team` → `references/rule-packs.md` §6 (pass rows need evidence; n-a lines grouped with reasons). End with one line `DONE <ID>` or `BLOCKED <ID> — <reason>`.
3. Skills to load: `ai-dev-team:implementation`; for screen work also `ai-dev-team:ui-ux-design` (for REAL/EASE checks only — no UI spec, no mockup: USER-3 says the leader picks the layout and you build it directly).
5. Rule list (must-read: plugin `skills/dev-team/references/rule-packs.md` §3 for BASE, `skills/dev-team/references/resource-budget.md` §7 for COST, `skills/ui-ux-design/references/authentic-design.md` §5 REAL, `skills/ui-ux-design/references/ease-of-use.md` §3 EASE, `skills/code-review-checklist/references/golden-review.md` §1 GOLDEN — paths under the plugin dir /home/vu-dev/.local/state/ai-dev-team/accounts/mvanvu/plugins/cache/mvanvu/ai-dev-team/1.0.92/skills/; read only the section behind a rule your task exercises) — BASE (all items), COST (all items), plus the packs named in your row, plus:
   - USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys."
   - USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot."
   - USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company."
   - USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits."
   - design_taste "minimal, nvim-like density; no decoration that costs space; a colourful themed look with its own background."

ADDENDUM (leader): `## Rule compliance` must be the TABLE of rule-packs.md §6 (one row per exercised rule with evidence, `n-a:` lines grouping the rest with reasons, USER-n rows with quoted text) and must pass `$TEAM_BIN/rule-checks.sh notes-table $TEAM_WS/04_dev_<ID>.md` before DONE. A prose line is sent back.
