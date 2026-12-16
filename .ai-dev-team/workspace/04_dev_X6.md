# X6 Agent terminal tab

Worktree /home/vu-dev/DEV/vr-ide/.worktrees/x6 (branch team/x6, base 397f2282). Base `cargo check --workspace --all-targets`: exit 0.

## Decisions
- D? (X6) Setting is the table `[agent]` key `command` (string, default `claude`), like `[remote]`; refused when empty, multi-line or over 200 characters (warning, default stays).
- D? (X6) The command is typed into the tab's own shell (a new shell in the workspace folder, then the line plus Enter), so arguments, aliases and PATH from the user's shell files work, and the same path serves local and SSH places. When the shell exits the tab stays and shows its exit as any terminal does.
- D? (X6) Command not found: no special handling, the shell prints its own error (test proves it).
- D? (X6) No local folder open: the home folder (same as a new terminal). SSH place: that place's root through the server shell (`add_server_tab`); not connected -> the existing not-connected notice.
- D? (X6) Key `ctrl+shift+a`, global and in `[terminal]` (same key, same command, no fallback). Free in keymap.toml and docs/keymap.md; not a desktop key; added to the --tui "window only" list. Palette command `terminal.agent` "Agent: Open Agent Terminal" (en/vi).
- D? (X6) "Same workspace" = same place and same start folder; only a running agent tab is focused, an exited one is not reused. A restored session brings agent tabs back as plain shells (terminals start fresh).
- D? (X6) place_table row `terminal.agent` = Placed (acts on the active place's folder and terminals).

## Files
- crates/vr-config/defaults/keymap.toml
- crates/vr-config/defaults/settings.toml
- crates/vr-config/src/lib.rs
- crates/vr-config/src/settings.rs
- crates/vr-config/tests/config.rs
- crates/vr-ide/src/app_tests.rs
- crates/vr-ide/src/commands/terminal.rs
- crates/vr-ide/src/i18n/en.toml
- crates/vr-ide/src/i18n/vi.toml
- crates/vr-ide/src/place_audit_tests.rs
- crates/vr-ide/src/place_table.rs
- crates/vr-ide/src/terminal_tests.rs
- crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_40x12.snap
- crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap
- docs/configuration.md
- docs/keymap.md
- docs/usage.md

## Tests added
vr-config (settings.rs agent_tests): agent_command_defaults_to_claude, agent_command_is_read_from_the_user_table, agent_command_refuses_empty_and_multi_line_values, agent_unknown_key_warns; config.rs keymap tables list the new key.
vr-ide (terminal_tests.rs): agent_command_opens_a_tab_in_the_workspace_folder_named_by_its_first_word (cwd = root, title = first word), agent_key_runs_the_agent_command, agent_command_focuses_the_running_tab_of_the_same_folder, agent_command_with_arguments_runs_through_the_shell, agent_command_not_found_shows_the_shell_error_and_keeps_the_tab, agent_command_without_a_folder_starts_in_the_home_folder.
Updated: app_tests default_keymap_obeys_user_5 (ctrl+shift+a in the window-only list), place_audit own-place count 2 -> 3.

## Snapshots changed
palette_vi_40x12, palette_vi_80x24 (the new palette row only).

## Failure cases
- no folder open: test agent_command_without_a_folder_starts_in_the_home_folder
- command with arguments: test terminal_tests::agent_command_with_arguments_runs_through_the_shell
- many workspaces: n-a: the key uses the active place's active root; same-folder match is by place + folder (test focuses only the same folder's tab)
- double press: test agent_command_focuses_the_running_tab_of_the_same_folder
- command not found: test agent_command_not_found_shows_the_shell_error_and_keeps_the_tab
- SSH place without connection: n-a: reuses add_server_tab's not-connected notice (remote_guard sweep passes with the new row)

## Red proof
Tests were written with the code; the first compile failed (duplicate field, fixed). Mutation proof not run (batch mode).

## Commands run
- cargo check --workspace --all-targets: finished clean
- cargo test -p vr-config: all ok
- cargo test -p vr-ide --lib -- place i18n palette keymap agent user_5 vietnamese snapshot terminal_tests: 436 passed, 0 failed
- cargo test -p vr-ide --test remote_guard: 36 passed, 1 ignored (before the last audit-count edit; that edit touches comments/test counts only)
- rustfmt only on changed .rs files

## USER-22 grep
No name removed; nothing to grep (0 hits).

## Self-review
Small diff; command typed into a fresh shell so nothing is interpolated by vr-ide. Agent tab matching reads `cwd` and `place`. Known limit: a custom-renamed agent tab still counts as the agent tab (title only differs).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-24 | pass | no git add/rm/stash/checkout used |
| BASE-14 | pass | cargo runs were background tasks, read once after completion |
| BASE-38 | pass | rustfmt run only on changed .rs files |
| COST-5 | pass | no background process left running |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | ctrl+shift+a only; docs/keymap.md table row; app_tests default_keymap_obeys_user_5 ok |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | folder, place, focus-or-open decided in code (open_agent) |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | no such names added |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | pass | nothing removed; 0 hits |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | docs/usage.md, keymap.md, configuration.md one line each |

n-a: REAL, EASE and GOLDEN rules (no new screen; a command and a tab title) · BASE-1..BASE-13, BASE-15..BASE-23, BASE-25..BASE-54 except those above (no dependency or commit change) · COST-1..COST-4, COST-6..COST-31 except those above
DONE X6

## Fix round 1
- MAJOR (settings.rs 200-character limit): fixed. Test `settings::agent_limit_tests::agent_command_of_200_characters_is_accepted_and_201_refused` (200 accepted, 201 refused with warning `agent.command`). Red proof: with the `> 200` check removed from a copy-backed edit, the test failed (`left: "aaaa..." right: "claude"`); restored with cp, `cmp` identical (log: qa-artifacts/X6/f1_red.log, green: f1_green.log).
- Minor, exited agent tab: test `terminal_tests::agent_command_does_not_reuse_an_exited_agent_tab` (command `exit 0`, second press gives a second tab, active = 1).
- Minor, SSH place: cheap with the existing helpers; test `remote_terminal_tests::remote_terminal_agent_runs_on_the_server_and_a_second_press_focuses_it` (server PTY, cwd = place folder, title `echo`, output seen, second press focuses and adds no tab).
- Minor: settings.toml comment now names "Agent: Open Agent Terminal".
- Minor: rustfmt applied to crates/vr-config/src/lib.rs (and the other changed .rs files).
- Run: `cargo test -p vr-config agent` 5 passed; `cargo test -p vr-ide --lib -- agent` all agent tests ok (f1_ide2.log).

## Files
- crates/vr-config/defaults/keymap.toml
- crates/vr-config/defaults/settings.toml
- crates/vr-config/src/lib.rs
- crates/vr-config/src/settings.rs
- crates/vr-config/tests/config.rs
- crates/vr-ide/src/app_tests.rs
- crates/vr-ide/src/commands/terminal.rs
- crates/vr-ide/src/i18n/en.toml
- crates/vr-ide/src/i18n/vi.toml
- crates/vr-ide/src/place_audit_tests.rs
- crates/vr-ide/src/place_table.rs
- crates/vr-ide/src/remote_terminal_tests.rs
- crates/vr-ide/src/terminal_tests.rs
- crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_40x12.snap
- crates/vr-ide/src/ui/snapshots/vr_ide__ui__tests__palette_vi_80x24.snap
- docs/configuration.md
- docs/keymap.md
- docs/usage.md

DONE X6
