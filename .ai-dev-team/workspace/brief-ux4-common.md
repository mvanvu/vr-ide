# Common brief lines — board 02_tasks-ux4.md (developers)

1. Put this in front of every command that uses these paths (each tool call is a new shell):
   `export TEAM_BIN=/home/vu-dev/.claude/plugins/cache/mvanvu/ai-dev-team/1.0.94/skills/project-profiling/references TEAM_STATE=/home/vu-dev/DEV/vr-ide/.ai-dev-team TEAM_WS=/home/vu-dev/DEV/vr-ide/.ai-dev-team/workspace TEAM_TOOLS=/home/vu-dev/.local/state/ai-dev-team/qa-tools`

10. Fixed lines:
   - Run `$TEAM_BIN` scripts; never read, list or open them or any path under the state or accounts folders.
   - Builds, binaries, logs and scratch output go only in `$TEAM_WS/qa-artifacts/<ID>/` (CARGO_TARGET_DIR there, CARGO_PROFILE_DEV_DEBUG=0); remove only that folder (BASE-54).
   - No faked User-Agent, no unofficial endpoints (BASE-34).
   - Before a red-proof mutation, debug line or other experiment, copy the file to `$TEAM_WS/qa-artifacts/<ID>/`; undo it with `cp` back and `cmp` before hand-back (BASE-51).
   - Run formatters only on the files you changed (BASE-38); regenerate snapshots once, after the code is final (COST-15) — accept with `cargo insta` only the snapshots your change is meant to alter, and list them by name.
   - Work only inside your own worktree: create it with `git -C /home/vu-dev/DEV/vr-ide worktree add /home/vu-dev/DEV/vr-ide/.worktrees/<id-lowercase> -b team/<id-lowercase> team/ux4` (team/ux4 = master 95e8819 plus merged UX4 tasks). Never touch the main tree except your notes file in $TEAM_WS. Do not commit (the plugin guard refuses agent staging); at DONE list every file you changed, added or deleted, one path per line, under `## Files` in your notes and in your DONE line's report; the leader commits them by name.
   - Cargo only through `$TEAM_BIN/run-heavy.sh` with `--manifest-path <your worktree>/Cargo.toml`: one `cargo check --workspace --all-targets`, then the related tests (`cargo test -p <crate> <filters>`). Full suite and clippy run at the batch gate.
   - Long commands run as background tasks; then end your turn (BASE-14). Stop only your own background tasks; never pkill/killall (BASE-15).
   - The user is away: never ask a question; take the recommended reading and write it in your notes as `D? (<ID>)`.
   - Code comments in English; no comment that narrates bug history. No AI attribution anywhere. Never name the user's other projects, hosts, accounts or company in any file (USER-21).
   - Keep your context small; at ~200k write progress to your notes so a fresh developer can continue.

9. Report: notes at `$TEAM_WS/04_dev_<ID>.md`: files changed, tests added (names), red proof, snapshots changed (names), `## Self-review`, and `## Rule compliance` as the TABLE of `ai-dev-team:dev-team` → `references/rule-packs.md` §6 (pass rows need evidence; n-a lines grouped with reasons; USER-n rows quote the rule). It must pass `$TEAM_BIN/rule-checks.sh notes-table $TEAM_WS/04_dev_<ID>.md`. End with one line `DONE <ID>` or `BLOCKED <ID> — <reason>`.

3. Skills to load: `ai-dev-team:implementation`; for screen work also `ai-dev-team:ui-ux-design` (REAL/EASE checks only — USER-3: no UI spec, no mockup; the layout is given in your row and brief).

5. Rule list (pack text under /home/vu-dev/.claude/plugins/cache/mvanvu/ai-dev-team/1.0.94/skills/: dev-team/references/rule-packs.md §3 BASE, dev-team/references/resource-budget.md §7 COST, ui-ux-design/references/authentic-design.md §5 REAL, ui-ux-design/references/ease-of-use.md §3 EASE, code-review-checklist/references/golden-review.md §1 GOLDEN; read only the section behind a rule your task exercises) — BASE, COST, the packs in your row, plus:
   - USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table."
   - USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot."
   - USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company."
   - USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits."
   - USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs."
   - design_taste "minimal, nvim-like density; no decoration that costs space; calm graphite chrome, accents only where they carry meaning."
