# Review X6 (team/x6 3a76b7f9)

Tools available: Read, Bash (read-only), Write (team files), Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-config/src/settings.rs:526 (tests agent_tests ~line 935) - the 200-character limit has no test
Scenario: the task claims "empty, multi-line, >200 chars refused", but agent_command_refuses_empty_and_multi_line_values only feeds "", "   " and "a\nb". Deleting `command.chars().count() > 200` (or making it 2000) leaves every test green, so a changed behavior is unproven.
Fix: add "x".repeat(201) to the refused list (it keeps "claude" and warns agent.command) and a 200-character value that is accepted (boundary).

[minor] crates/vr-ide/src/terminal_tests.rs - no test that an exited agent tab is not reused, and none for the SSH path
Scenario: the notes say "only a running agent tab is focused" and that an SSH place uses the place root. `t.running()` and `t.place == place && t.cwd == dir` can be dropped or changed without any test failing. SSH is covered only by the remote_guard row sweep.
Fix: one test that exits the agent shell, runs terminal.agent and expects a second tab. An SSH test only if the existing fake-remote harness makes it cheap.

[minor] crates/vr-config/defaults/settings.toml:65 - the comment says "Agent: Open in the palette" but the palette title is "Agent: Open Agent Terminal" (vi: "Agent: Mở dòng lệnh agent")
Fix: use the real title.

[minor] crates/vr-config/src/lib.rs:26 - the changed `pub use settings::{...}` line is about 112 characters; rustfmt would wrap it (the notes say rustfmt ran only on changed files).
Fix: run rustfmt on lib.rs.

## Checks with no finding
- Key: ctrl+shift+a appears once in [global] and once in [terminal]. It is the same command in two contexts, as ctrl+n and ctrl+w are, so it is not a duplicate and not a fallback key. Nothing else uses ctrl+shift+a in keymap.toml, docs/keymap.md or the code (`ctrl+a` = select all is a different chord). It is not a desktop key. It is in the --tui "window only" list (app_tests default_keymap_obeys_user_5 and the keymap.md note).
- Injection: the typed line is only `settings.agent.command.trim()` plus `\r`. Workspace path and place name are not interpolated. The folder reaches the shell as the spawn cwd, never as text. The setting is the user's own config. `parse` refuses empty, over 200 characters (counted in chars) and any control character (newline, ESC, tab), so one line goes to the shell.
- Prompt race: the line is written to the pty right after spawn, and the pty queues it until the shell reads. This is the same mechanism as the existing `/run` / `type_line` path, so I filed nothing. It is uncertain only for a shell whose startup flushes typeahead.
- Focus logic: it matches agent tab, running, same place and same cwd. For SSH, `dir` is built as `spawn_remote_sized` stores it (`d.on(place)`), so the match is consistent. An exited tab is not reused. A restored session gives plain shells.
- SSH: `add_server_tab` is used, so the not-connected notice is reused. place_table `terminal.agent` = Placed, and the own-place count in place_audit was updated.
- USER-21 / USER-25: the docs are plain (configuration, keymap, usage). i18n has en and vi entries.
- Tests that would fail without the feature: all six terminal tests call terminal.agent or its key, which does not exist without it. config tests cover the default, the table, the unknown key and the empty and multi-line refusals. The 201-character case is not covered (see the major finding).

## Files read
Diff team/x6~1..team/x6 (all 17 files); commands/terminal.rs (functions around spawn_remote, add_placed_tab, add_server_tab, send, server_tab_dir, new_tab_place); keymap.toml; the notes 04_dev_X6.md.

## Rule check
| rule | result | evidence |
|---|---|---|
| USER-5 | pass | One key for one command; the global and [terminal] bindings are the same command. No grep hit for a conflict. Not a desktop key. In the --tui list. |
| USER-21 | pass | en and vi strings added; palette title translated. |
| USER-25 | pass | docs/configuration.md, keymap.md and usage.md are plain. |
| GOLDEN-1 | pass | Two palette_vi snapshots changed. The diffs are only the new row and the rows it pushes down. |
| Command safety / quoting | pass | Only the user setting is typed; no other value is interpolated. |
| Setting validation | fail (test gap) | The code refuses empty, multi-line and over 200 characters; the 200 limit is untested. |
| Tests cover claimed behaviours | fail | Missing the 201-character case. The exited-tab and SSH paths are untested (minor). |

## Re-check (fix round 1, 7170ac6e)
- Major fixed: agent_command_of_200_characters_is_accepted_and_201_refused covers both sides of the limit. It fails if the `> 200` check is removed or loosened.
- Exited-tab test (agent_command_does_not_reuse_an_exited_agent_tab): fixed. It fails without the `t.running()` guard.
- SSH test (remote_terminal_agent_runs_on_the_server_and_a_second_press_focuses_it): fixed. It checks a remote tab, the place root as cwd, the title, and that a second press focuses the tab.
- settings.toml comment now matches the palette title; lib.rs `pub use` is wrapped. No new finding; the round touched tests, one comment and formatting only.

APPROVED X6
