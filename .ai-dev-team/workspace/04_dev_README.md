# README — bring README.md up to date
Worktree .claude/worktrees/readme (team/readme). Docs task, no cargo run (USER-20). Only README.md changed.

## Sections changed and sources
- Contents line + new **Features** section (after intro, before Requirements): one line per requested item with links; claims from the sections below.
- Quick start, welcome bullet: Disk Cleanup button, recent files/workspaces, accounts, almanac card. Sources: ui/welcome.rs:919-931 (full layout button, LOCAL only, needs spare rows), ui/welcome.rs:1194-1201 (compact layout button when `row + 3 < rows`), ui/welcome.rs:965-983 (accounts), 667-676 (recent rows), ui/welcome_calendar.rs:959-973 (good hours, Hoàng Đạo), ui/welcome.rs:1142/1267 (week strip).
- Quit guard: one question, Cancel first, cleanup stop/wait, reload refused. Sources: commands/app.rs:44-94 (one dialog, `selected = 2` when running work), commands/cleanup.rs:725 EXIT_WAIT (5 s), event_loop.rs:159-186, i18n en.toml:444-446 and 1261, commands/app.rs:23 ("IDE: Reload"); notes 04_dev_Q1.md, 04_dev_P5-C.md.
- New **Disk Cleanup** section: docs/cleanup.md (categories, "up to", age, confirm dialog, Stop, throttle/typing pause, log `<state>/cleanup/log-YYYYMMDD.txt`), docs/commands.md:258-274 (palette entry, no default key, local only), cleanup/throttle.rs:40.
- Git: server places, `.git` outside the opened folder gets one notice, refresh after edits only. Source: 04_dev_BUG-W1.md (git.rs watch_repo/watchable, `git.parent_not_watched`), 04_dev_P5-C.md (linked worktree watch), docs/remote.md:141.
- Remote workspace: Forget keeps copies another place may use. Source: 04_dev_P5-S.md S-1, docs/remote.md:200-216. SSH sections otherwise unchanged; they still read right.
- Dev team: monitor paragraph checked against docs/team.md (present, correct); added hang-up/back shortcuts. Source: ai/team_cmds.rs:1-12, ai/mod.rs:121-126, docs/team.md:460-462.
- Scope and roadmap: rewritten (built now / not yet: LSP). No LSP client in crates (grep: only the `lsp` column of languages.toml, crates/vr-config/tests/languages.rs:52).

## Items checked in Features
Verified in README/docs/code: `--install-desktop` (cli.rs, desktop.rs), IME (README Window section), trash delete (docs/keymap.md:134), AI tools list (README AI panel), f12 (docs/keymap.md:78), ctrl+i edit (docs/keymap.md:20), cross-place copy refused and local-only locked (docs/remote.md:51-58), remote-recent (docs/remote.md:256).
Wording changed from the brief: "delete to trash (restorable)" written as "delete to the system trash" (restoring is the file manager's, not vr-ide's). Nothing left out as non-existent except LSP, listed as not yet.

## Open points for the leader
- Almanac language: written as "in Vietnamese in every UI language" per the leader's message. On master (without U-5) the card's labels (Solar, Lunar, weekdays, month title) come from i18n and follow the UI language (en.toml:44-49), so that sentence is true only once U-5 merges. It depends on U-5; do not push before it merges.
- "Linked worktrees" and "parent repos" for git are covered in the Git paragraph only as the parent-repo notice; linked-worktree watching is a server-place fix (P5-C) and is not named in README.
- Benchmark section still names M4 (syntax highlighting) as a measurement label; left unchanged (history of the measurement).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | no git write command run |
| BASE-24 | pass | nothing staged |
| COST-8 | pass | Edit/Write only, batched |
| USER-20 | pass | no cargo command |
