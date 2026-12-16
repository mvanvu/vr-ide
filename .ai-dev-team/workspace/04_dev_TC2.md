# TC2 Terminal command feedback like VS Code (OSC 133 marks, gutter, jump keys, exit line, bold in bright)
Worktree /home/vu-dev/DEV/vr-ide/.worktrees/tc2 (branch team/tc2 from team/ux4 5478bd8b). Side fe, model opus. Not committed (leader commits, see ## Files).

## Progress
- base: `cargo check --workspace --all-targets` on the fresh worktree: exit 0 (1m06s).
- VS Code source read (raw.githubusercontent.com/microsoft/vscode/main, copies in qa-artifacts/TC2/vscode/): see ## VS Code source.
- design fixed (below); notes written before code.

## VS Code source (USER-26)
| What | File | Value / behaviour | vr-ide |
|---|---|---|---|
| mark sequences | src/vs/workbench/contrib/terminal/common/scripts/shellIntegration-bash.sh, shellIntegration-rc.zsh | `A` prompt start + `B` prompt end wrapped around PS1 (`\[..\]` bash, `%{..%}` zsh); `C` before the command runs (bash DEBUG trap / zsh preexec); `D;<status>` in precmd, bare `D` when no command ran. VS Code emits OSC 633 and also reads 133 | vr-ide emits OSC 133 A/B/C/D the same way |
| user's rc sourced | same files + shellIntegration-env.zsh / -profile.zsh / -login.zsh | bash: `--init-file` script that sources `~/.bashrc`; zsh: `ZDOTDIR` points at VS Code's folder whose `.zshenv/.zprofile/.zshrc/.zlogin` source the user's own from `USER_ZDOTDIR`, then give ZDOTDIR back | same mechanism; files written to vr-ide's state folder, the user's files untouched |
| PROMPT_COMMAND / precmd chain | shellIntegration-bash.sh `__vsc_prompt_cmd_original` | the user's PROMPT_COMMAND runs first with `$?` restored, then the mark; an existing DEBUG trap is kept and run after | same |
| decoration colours | src/vs/workbench/contrib/terminal/common/terminalColorRegistry.ts | `terminalCommandDecoration.defaultBackground` dark `#ffffff40`; `.successBackground` dark `#1B81A8`; `.errorBackground` dark `#F14C4C` | default = white at 25 % blended on the terminal background; success `#1B81A8`, error `#F14C4C` (contrast fit below) |
| icons | src/vs/workbench/contrib/terminal/browser/terminalIcons.ts | incomplete `circle` (outline), success `circle-filled`, error `error-small` | `○` / `●` / `●` in the error colour (a cell has no small error codicon; colour carries it, the hover names the code) |
| placement | browser/xterm/decorationStyles.ts, media/terminal.css | 16 px icon in the margin left of the prompt's first line (`MarginLeft -17`); colour = the CSS `color` of `.terminal-command-decoration` (success), `.error`, `.default` | one gutter column left of the grid, on the prompt's first row |
| hover | decorationStyles.ts `getTerminalDecorationHoverContent` | "Command executed {ago}, took {duration} and failed (Exit Code {n})", "Command executed {ago} and took {duration}"; no hover while running | same texts (en, vi) on a one-row hover when the pointer is on the mark |
| separator between commands | terminal.css, terminalColorRegistry.ts | VS Code draws none (only the hover command guide and the navigation highlight) | none drawn (D? (TC2)) |
| jump keys | browser/terminalActions.ts `ScrollToPreviousCommand` / `ScrollToNextCommand` | `ctrl+up` / `ctrl+down` (cmd on mac) when the terminal has focus | `ctrl+up` / `ctrl+down` in `[terminal]` |
| jump behaviour | browser/xterm/markNavigationAddon.ts | targets = commands that ran (`skipEmptyCommands`); from the bottom: last command; scrolled: the one above/below the viewport top; past the ends: scroll to top / bottom; scrolls only when the target is not on screen, to `line - rows/4`; resets to the bottom on input; the target gets a highlight in `focusBorder` | same state machine in vr-term; highlight = the target's mark on the focus colour until the next key |
| exited line | src/vs/platform/terminal/common/terminalStrings.ts `formatMessageForTerminal` | `ESC[7m * ESC[0m` then ` message ` in default colours | the banner starts with a reversed ` * ` badge, the text in the terminal's own colours |

## Design (decided; follow it)
- vr-term: OSC 133 sequences are cut out of the byte stream in `Feed::feed` (crates/vr-term/src/terminal.rs) by `marks::find_mark` (new crates/vr-term/src/marks.rs), next to the existing `alt::find_switch` scan. `marks::apply` keeps a per-terminal `marks::Log` (records: seq, ran, exit, empty, started, ended; cap MAX_RECORDS 8192) and, on `A`, sets the emulator's hyperlink template to a stamp URI `"\0vr-ide-command:<seq>"` (a program can never send NUL in OSC: vte 0.15 `advance_osc_string` ignores 0x00) so the prompt's cells carry the command number; any later mark clears the template. Commands thus survive scrollback/reflow and vanish with their lines. Stamps are filtered out of `snapshot::hyperlinks` (links never see them).
- `Capture::prompt_rows()` (snapshot.rs) = rows where a stamp starts (row above, incl. the history line above the view `Capture.above`, has another seq). `Terminal::snapshot_marked() -> (Grid, Vec<CommandMark>)`; `snapshot()` = `.0`. Empty commands (D without code and no C) get no mark. Composed (kept alt screen of an exited program) → no marks.
- New pub types in types.rs: `CommandState {Pending, Running, Success, Failed(i32)}`, `CommandMark {row, state, started, took, current}`.
- `Terminal::scroll_to_command(up) -> offset`: VS Code markNavigationAddon state machine (Nav::{Top, Bottom, Command(seq)} in Shared.nav; reset to Bottom in `write()`); targets only commands that ran; scroll only when off screen, to line - rows/4.
- Lock order: emulator lock, then `marks`, then `nav` (never the reverse).

## Done (unverified: tree not compiled since the Feed::feed edit)
- crates/vr-term/src/types.rs: CommandState, CommandMark added.
- crates/vr-term/src/marks.rs: new, with unit tests (parse incl. malformed / split / nested / missing D / cap / stamp detection). Uses `crate::terminal::test_size` (added, #[cfg(test)]).
- crates/vr-term/src/snapshot.rs: stamp filter in `hyperlinks`, `Capture.above`, `prompt_rows()`.
- crates/vr-term/src/terminal.rs: `use crate::marks::{self, Mark}`; Shared.marks/nav + init in Parts::new; Nav enum; write() resets nav; snapshot_marked; scroll_to_command; Feed::feed partly rewritten (mark scan before the alt switch scan, `shift` closure; `mark = shift(mark, end)` after a switch).

## Left (next developer, in order)
1. Finish `Feed::feed` (terminal.rs ~line 1140): it calls `self.mark(m)` — add
   `fn mark(&mut self, m: Mark) { let s = self.shared; change_term(s, |term| marks::apply(term, &mut lock(&s.marks), m, Instant::now())); }`.
   Also cache the `alt::find_switch` result like `mark` (now it rescans `rest` after every mark: O(n·k) on a flood of marks) — compute once, shift by `end` after a mark is consumed, recompute after a switch is consumed. `Found::Partial` of either: parse up to it and hold the tail.
2. lib.rs: `mod marks;` and export `CommandMark, CommandState`.
3. `cargo check` (run-heavy, --manifest-path worktree, CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/TC2/target); then `cargo test -p vr-term marks` + an integration test in crates/vr-term/tests/ (new marks.rs): printf OSC 133 from `sh -c` (common::spawn) → snapshot_marked rows/states; marks survive scrolling into history and a resize/reflow; jump keys (scroll_to_command up/down from bottom, top, after manual scroll); flood of marks keeps the backpressure tests green.
4. Shell integration scripts (vr-ide side): crates/vr-ide/src/commands/terminal/shell/{vr-ide.bash, zshenv, zprofile, zshrc, zlogin} embedded with include_str!, written by a new crates/vr-ide/src/commands/terminal/integration.rs into `vr_config::paths::state_dir()/shell-integration/` (create 0700, write temp+rename only when content differs). bash: args `--init-file <file>`, env `VR_IDE_INJECT=1`; script sources /etc/bash.bashrc (D? (TC2): Debian reads it for interactive shells, --init-file skips it) then ~/.bashrc, unsets VR_IDE_INJECT, guards double load with a non-exported var, wraps PS1 `\[\e]133;A\a\]…\[\e]133;B\a\]` re-wrapping when PS1 changes (VS Code __vsc_update_prompt), C from a DEBUG trap only for the user's command (not the prompt function; keep an existing DEBUG trap and run it), D;$? in PROMPT_COMMAND run after the user's PROMPT_COMMAND with $? restored (VS Code __vsc_prompt_cmd_original); bare D when no command ran. zsh: env ZDOTDIR=<dir>/zsh, VR_IDE_USER_ZDOTDIR=${ZDOTDIR:-$HOME}; the four files source the user's own from VR_IDE_USER_ZDOTDIR and restore ZDOTDIR (VS Code shellIntegration-env/profile/rc/login.zsh); add-zsh-hook precmd/preexec. zsh is NOT installed on this machine: test bash only, record it. Other shells: unchanged, no marks. Unit tests use /bin/sh (TerminalPanel.shell in cfg(test)), so geometry of existing tests is unchanged; add a field `integration: Option<PathBuf>` on TerminalPanel (None in cfg(test), else state_dir().join("shell-integration")), `spawn()` returns whether it injected → `TermTab.marks: bool`. SSH tabs: no integration → `D? (TC2)` limit (remote helper path not simple).
5. TermTab: `commands: Vec<CommandMark>` refreshed from `snapshot_marked` in `refresh()`; `gutter() -> u16` = 1 when `marks`. A helper `cells_area(tab, area)` shrinks the left column; apply in `fit`, `fit_slot`, `render_cells`, `grid_mouse` (gutter column → set `tab.mark_hover = Some(row)` on Moved, else None; return), both `clamp_cell(held_area…)` uses in handle_mouse, `links::mouse`/`links::underline` areas. Do NOT touch render_separator / render_top_divider / layout.rs / ui/mod.rs / vr-window app.rs (SP1).
6. View (ui/terminal_view.rs render_cells): gutter mark per command row: Pending/Running `○` in `term_mark_default`, Success `●` `term_mark_success`, Failed `●` `term_mark_error`; `current` → bg = theme.focus fg. Hover row (one row below the mark, above when at the bottom) in theme.popup with VS Code text: "Command executed {ago}, took {took} and failed (Exit Code {code})" / "Command executed {ago} and took {took}"; none while running (VS Code). i18n en+vi keys for these and units (VS Code date.ts fromNow short words: now <30 s, "{n} secs ago", "{n} mins ago", "{n} hrs ago", "{n} days ago" + singulars; getDurationString: "{n}ms", "{n}s" (ms/1000), "{n} mins", "{n} hrs", "{n} days").
7. Theme tokens (theme.rs + theme/palette.rs, separate from SP1's panel token): term_mark_success #1B81A8 (3.65:1 on #1e2127), term_mark_error #F14C4C (4.51:1), term_mark_default = #ffffff at alpha 0x40 blended on tbg (2.29:1) lifted in alpha until 3:1 (non-text floor). Test the 3:1 floor.
8. Bold in bright (D-UX4-11): in `style_with`, `(TermColor::Indexed(i), Some(p)) if i < 8 && f.bold && fg` → `p.bold_colour(i)` (move `let f = cell.flags` above `resolve`). Test in terminal_view tests (cell_style).
9. Exited line (VS Code formatMessageForTerminal): banner = reversed " * " (fg terminal_bg on terminal_fg) + " " + text in terminal_fg/terminal_bg; width forms account for 4 extra cells. Update the snapshots that show the banner (list by name).
10. Commands: `terminal.scroll_to_prev_command` "Terminal: Scroll to Previous Command" (ctrl+up), `terminal.scroll_to_next_command` "Terminal: Scroll to Next Command" (ctrl+down) in COMMANDS, place_table.rs (Any), keymap.toml [terminal] (VS Code binds them always while the terminal has focus — copy it), i18n en/vi, docs/keymap.md rows, README one line, run via TermTab method calling `Terminal::scroll_to_command` then `refresh()`.
11. Tests, red proofs (copy a file to qa-artifacts/TC2 before a mutation; cp back + cmp), rustfmt on changed files, notes ## Files / Tests / Self-review / Rule compliance table (rule-checks.sh notes-table), DONE.

## Failure cases (planned tests)
- fake marks from program output (cat a file): accepted, display only — test marks.rs + integration test printing marks from `sh -c`.
- malformed / split / nested / missing D: test marks.rs::{malformed_marks_are_dropped_or_left_to_the_emulator, a_mark_split_across_reads_is_held_until_it_completes, nested_and_stray_marks_change_only_the_newest_prompt, a_missing_d_leaves_the_command_running_and_the_next_prompt_starts_its_own}.
- rc wrapper breaking prompt / PROMPT_COMMAND / DEBUG trap chains: planned real-bash test (user rc with PROMPT_COMMAND and a DEBUG trap; both still run, $? preserved, PS1 text unchanged on screen).
- marks drifting after resize/reflow: planned vr-term integration test (resize narrower, prompt row still marked).
- flood performance: planned test with many marks + the existing backpressure.rs run.
- log growth: test marks.rs::the_log_keeps_at_most_its_cap.

## Part 1 (developer 2)
### Progress
- Left 1 done: `Feed::mark`; `Feed::feed` caches both the next mark and the next screen switch (each shifted when the other is consumed, rescanned only past its own consumption); `mod marks` + `CommandMark`, `CommandState` exported. `cargo check -p vr-term --all-targets` exit 0; `cargo test -p vr-term --lib` 44 passed; new `crates/vr-term/tests/marks.rs` 8 passed.
- Left 2 done (rc wrapper, wired in vr-term): `crates/vr-term/src/integration.rs` + scripts `crates/vr-term/src/shell/vr-ide.bash`, `crates/vr-term/src/shell/zsh/{zshenv,zprofile,zshrc,zlogin}` (embedded with `include_str!`). `SpawnExtras.shell_integration: Option<PathBuf>` = folder the scripts are written to; `Terminal::spawn_with` injects for bash / zsh, `Terminal::shell_integration()` says whether it did. vr-ide's local `spawn()` (crates/vr-ide/src/commands/terminal.rs) passes `state_dir()/shell-integration` (None under cfg(test)). No UI change.
- Real bash tests found two script defects, fixed: (1) a line of only a subshell `(exit 3)` runs no DEBUG trap in the shell → no C → no mark; fixed by treating a history-number increase seen at the prompt command as "a command ran" (HISTCMD probe: empty line keeps it, a subshell line raises it); (2) test-side races (prompt not yet printed) fixed in predicates.

### VS Code source used in part 1 (USER-26)
| What | File (microsoft/vscode main, copies in qa-artifacts/TC2/vscode/) | VS Code | vr-ide |
|---|---|---|---|
| which shells / args get it | src/vs/platform/terminal/node/terminalEnvironment.ts `getShellIntegrationInjection`, `areZshBashFishLoginArgs`, `shellIntegrationArgs` | bash: no args → `--init-file <script>`; only `-l`/`--login` (beside `-i`/`--interactive`, case-insensitive) → same + `VSCODE_SHELL_LOGIN=1`; zsh: no args → `-i`, login → `-il`, ZDOTDIR = its folder, USER_ZDOTDIR = env ZDOTDIR or home; anything else: no injection; `VSCODE_INJECTION=1` | same rules (`integration::inject`), variables `VR_IDE_INJECTION`, `VR_IDE_SHELL_LOGIN`, `VR_IDE_USER_ZDOTDIR`; folder = vr-ide state folder (0700, files 0600, temp + rename, rewritten only when content differs) instead of VS Code's sticky /tmp folder |
| bash rc | shellIntegration-bash.sh | sources ~/.bashrc, or for login /etc/profile then the first of ~/.bash_profile, ~/.bash_login, ~/.profile; guard var; PS1 wrapped `\[A\]..\[B\]` and re-wrapped when PS1 changes; C from the DEBUG trap (user's DEBUG trap kept, `__vsc_preexec_all`); user's PROMPT_COMMAND run with `$?` restored, then D;status (bare D when no command) | same; OSC 133 instead of 633; no E/P/env reports |
| zsh rc | shellIntegration-rc.zsh, -env.zsh, -profile.zsh, -login.zsh | the four files source the user's from USER_ZDOTDIR and give ZDOTDIR back; HISTFILE kept at the user's; precmd / preexec via add-zsh-hook; PS1 wrapped `%{A%}..%{B%}`, put back before each command | same, OSC 133; no RPROMPT/PS2 marks (633-only H/I/F/G) |

### Deviations (D? (TC2))
- D? (TC2) empty line: VS Code emits C then a bare D for an empty Enter (and hides it with the E command text); vr-term has no E, so both scripts send no C for an empty line → a bare D without C = "empty" → no mark (marks.rs design).
- D? (TC2) user DEBUG trap: VS Code's `__vsc_preexec_all` runs the user's DEBUG trap only once per command line (inside its "first command" check); vr-ide runs it for every simple command as bash would without integration (the brief's failure case: the user's chains keep working).
- D? (TC2) PROMPT_COMMAND array (bash 5.1+): VS Code copies only element 0 (`${PROMPT_COMMAND:-}`); vr-ide copies all entries and unsets the array before setting its own, so every entry runs once, in order (test bash_keeps_a_prompt_command_array_and_a_ps1_set_later).
- D? (TC2) subshell-only lines: marked via the HISTCMD rise; a subshell-only line that history does not record (HISTCONTROL=ignorespace with a leading space, `set +o history`) gets no mark — VS Code shows such a line as a command with no exit code.
- D? (TC2) /etc/bash.bashrc: NOT sourced by the script — probe `bash --init-file /dev/null -i` on this machine (bash 5.3) still reads it (Debian PS1 and command_not_found_handle present), same as VS Code; the previous note's plan to source it is dropped.
- D? (TC2) zsh is not installed here: `zsh_runs_the_users_rc_and_marks_each_command_where_installed` returns early ("zsh not installed: skipped"); the zsh scripts are proven only by `integration::tests::zsh_gets_interactive_flags_and_its_own_zdotdir_pointing_back_at_the_users` (args, env, files written). QC on a machine with zsh must run that test.
- D? (TC2) SSH tabs: no integration (remote helper path), unchanged from the plan.

### Tests added (part 1)
- crates/vr-term/src/marks.rs (unit, written by developer 1, now compiled and green): each_mark_is_found_with_either_terminator, options_after_the_letter_are_accepted_and_negative_codes_kept, malformed_marks_are_dropped_or_left_to_the_emulator, a_mark_split_across_reads_is_held_until_it_completes, a_full_cycle_ends_in_success_or_failure_with_the_code_and_the_time, an_empty_command_line_shows_no_mark, a_missing_d_leaves_the_command_running_and_the_next_prompt_starts_its_own, nested_and_stray_marks_change_only_the_newest_prompt, the_log_keeps_at_most_its_cap, stamps_are_told_from_program_links.
- crates/vr-term/src/integration.rs (unit): bash_with_no_arguments_or_a_login_flag_gets_the_init_file, zsh_gets_interactive_flags_and_its_own_zdotdir_pointing_back_at_the_users, other_shells_and_other_arguments_start_unchanged, scripts_are_rewritten_only_when_they_differ_and_a_failed_write_starts_plain, the_folder_is_private.
- crates/vr-term/tests/marks.rs (PTY + emulator): marks_from_a_shell_become_commands_on_their_prompt_rows (A/B/C/D;exit, empty line, sequences never on screen, stamps no links), a_mark_cut_across_reads_still_counts_and_leaves_no_trace, marks_and_screen_switches_in_one_read_are_both_applied_in_order (cached scans), a_command_follows_its_prompt_into_the_history_and_through_a_reflow (history, wider and narrower reflow, wrapped prompt = one mark), a_command_is_gone_with_its_lines (clear incl. history), a_program_cannot_forge_a_stamp (OSC 8 with a NUL-prefixed URI), jumps_go_from_command_to_command_like_vs_code (scroll_to_command up/down, bottom, top, hand scroll, input clears the target, pending prompt never a target), a_flood_of_marks_streams_through (200 000 commands, worst snapshot < 2 s, every visible row marked).
- crates/vr-term/tests/shell_integration.rs (real bash 5.3): bash_runs_the_users_rc_and_marks_each_command_with_its_status (user PS1 unchanged on screen, Failed(1)/Failed(3)/Success, empty line no mark, `$?` kept in prompt and command line, user's PROMPT_COMMAND saw `pc1 pc1 pc3 pc0`, user's DEBUG trap runs, .bashrc byte-identical, injection variable gone), bash_keeps_a_prompt_command_array_and_a_ps1_set_later, a_bash_login_shell_reads_the_users_profile, other_shells_and_argument_lists_start_unchanged (sh and `bash -c` start unchanged, nothing written), zsh_runs_the_users_rc_and_marks_each_command_where_installed (skips here: no zsh).
- crates/vr-term/tests/common/mod.rs: `Wake::wait` made pub for the new tests.

### Red proof (BASE-51: copies in qa-artifacts/TC2/red/, restored with cp, `cmp` clean)
- terminal.rs: the cached switch kept unshifted after a mark (`start, end: e` instead of `start - end, e - end`) → marks_and_screen_switches_in_one_read_are_both_applied_in_order FAILED (reader thread panicked at terminal.rs:1215 slicing).
- marks.rs: STAMP without the leading NUL → a_program_cannot_forge_a_stamp FAILED (marks.rs:174, the forged link became a command).
- vr-ide.bash: the `$?` restore before the user's PROMPT_COMMAND removed → bash_runs_the_users_rc_and_marks_each_command_with_its_status FAILED (shell_integration.rs:115, pc.log lost the statuses).
- red-first: bash_runs_the_users_rc_and_marks_each_command_with_its_status failed on `(exit 3)` (no mark, shell_integration.rs:107) before the HISTCMD fix.

### Commands run + result (final code)
- `run-heavy.sh cargo check --workspace --all-targets --manifest-path .worktrees/tc2/Cargo.toml`: exit 0, no warnings.
- `run-heavy.sh cargo test -p vr-term`: all green — lib 49, alt_exit 10, attach 12, backpressure 8 (TS3), env 1, flood 1 (+1 ignored strict, as on base), hyperlink 3, leak 1, many_floods 1 (+1 ignored), marks 8, place 2, pty 22, selection 5, shell_integration 5, withheld 1.
- `run-heavy.sh cargo test -p vr-ide terminal`: 245 passed, 1 failed: not mine: crates/vr-ide/src/app_tests.rs::legacy_terminal_notice_lists_only_unreachable_user_keys — `only those three: Unavailable: ctrl+shift+a, ctrl+shift+f, ctrl+shift+r, ctrl+shift+s` (left 3, right 2). Rerun once: same. Cause: the base's ctrl+shift+a binding (commit cb0d16a9, agent CLI key) is not in that test's expected list; this task touches no keymap. Left for the leader (another task's file).
- marks + shell_integration ran 4x in a row green after the predicate fixes (no flake).
- rustfmt --edition 2024 on the changed .rs files only.

## API for part 2
All in `vr_term` (crates/vr-term/src/lib.rs exports):
- `Terminal::snapshot_marked(&self) -> (Grid, Vec<CommandMark>)` — the grid as `snapshot()` (which is now `snapshot_marked().0`) plus one `CommandMark` per prompt that starts on the view (row = view row of the prompt's first row; a wrapped prompt gives one mark). Empty command lines (bare D, no C) give none. When the kept alternate screen of an exited program is composed over the view, the list is empty.
- `CommandMark { row: usize, state: CommandState, started: Option<Instant>, took: Option<Duration>, current: bool }` — `started` set by C, `took` = C..D once D came; `current` = the target of the last jump until input is written (`Terminal::write` resets it).
- `CommandState::{Pending, Running, Success, Failed(i32)}` — Pending: prompt shown, nothing ran (or the end is unknown); Running: C without D; Success: D;0; Failed(n): D;n≠0. VS Code shows no hover while running.
- `Terminal::scroll_to_command(&self, up: bool) -> usize` — VS Code "Scroll to Previous/Next Command" (markNavigationAddon); returns the new display offset; call `refresh()` after it. Only commands that ran are targets.
- `Terminal::shell_integration(&self) -> bool` — the shell was started through the scripts (bash/zsh, plain args); use it for `TermTab.marks` / the gutter width (1 column when true). Attached (SSH) terminals: false.
- `SpawnExtras.shell_integration: Option<PathBuf>` — set by vr-ide's local `spawn()` in crates/vr-ide/src/commands/terminal.rs to `vr_config::state_dir().join(SHELL_INTEGRATION_DIR)` (`"shell-integration"`), `None` under cfg(test). Unit tests run /bin/sh, so no vr-ide test geometry changes; a vr-ide test that wants marks can print OSC 133 from /bin/sh (see crates/vr-term/tests/marks.rs `command()`), no shell needed.
- Lock order inside vr-term: emulator, then `marks`, then `nav`.
- Items 3-8 of the original "Left" list (gutter, drawing, theme tokens, bold in bright, exited line, commands/keys, i18n, docs) are untouched.

### Self-review (part 1; whole task in ## Self-review below)
- Forged marks: any output can add/end commands (as VS Code); only the gutter changes, nothing runs. A forged stamp is impossible (NUL never reaches an OSC string): test a_program_cannot_forge_a_stamp; stamps are filtered out of links (snapshot.rs).
- `$?` / prompt: the user's PS1 text is unchanged on screen, `$?` reaches the prompt, the command line and the user's PROMPT_COMMAND; the user's DEBUG trap still runs (shell_integration tests).
- Reflow drift: stamps live in the cells, so they move with re-wrapped lines (wider and narrower tested).
- Flood: one scan per byte per kind (mark / switch) — cached offsets; 200 000-command flood test and TS3 backpressure/flood suites green.
- Log growth: capped at MAX_RECORDS 8192 (unit test).
- Script install: 0700 folder, 0600 files, temp + rename, rewritten only on change; a failed write starts the shell plain (unit test). Concurrent starts use distinct temp names (pid + counter).
- Not done in part 1 by design: UI, keys, i18n, docs (part 2).
- Open: zsh untested in a real zsh (D? above).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to crates/vr-term (marks, integration, scripts, spawn wiring, tests) and the one `spawn()` extras line in crates/vr-ide/src/commands/terminal.rs; see ## Files |
| BASE-2 | pass | public API as designed in ## Design and ## API for part 2 (snapshot_marked, CommandMark, CommandState, scroll_to_command) plus `SpawnExtras.shell_integration`, `Terminal::shell_integration` |
| BASE-3 | pass | red proofs above (3 mutations + red-first `(exit 3)` failure); round 2: 5 real-bash tests red on 9338d9a3 (qa-artifacts/TC2/r2/red2.log, red-debug-form.log) |
| BASE-4 | pass | trimmed outputs under "Commands run + result (final code)" |
| BASE-5 | pass | every cargo run through `$TEAM_BIN/run-heavy.sh` with `--manifest-path .worktrees/tc2/Cargo.toml` |
| BASE-6 | pass | comments in English, describe behaviour; no history narration (marks.rs, integration.rs, vr-ide.bash, zsh files) |
| BASE-9 | pass | scripts folder 0700 / files 0600, temp + rename (integration.rs::the_folder_is_private, scripts_are_rewritten_only_when_they_differ_and_a_failed_write_starts_plain); stamp forgery impossible (a_program_cannot_forge_a_stamp) |
| BASE-14 | pass | final check + test runs as one background task, read once after its notice |
| BASE-15 | pass | stopped no process; no pkill |
| BASE-16 | pass | reused alt::find_switch scan pattern, common test helpers (spawn, wait_for, Wake), existing hyperlink template of alacritty for stamps |
| BASE-19 | pass | progress lines in ## Part 1 (developer 2) written after each step |
| BASE-24 | pass | no git add/stash/checkout; tree left for the leader |
| BASE-25 | pass | workspace check exit 0 + related tests (vr-term all, vr-ide terminal) as given in the brief's Commands line |
| BASE-32 | pass | D-UX4-19 reader design kept (marks parsed in Feed on the reader under the emulator lock, panic handling untouched: terminal::reader_panic_tests green); D-UX4-11 not touched (part 2) |
| BASE-34 | pass | VS Code source fetched from the official raw.githubusercontent.com/microsoft/vscode with plain curl (no faked UA) |
| BASE-38 | pass | rustfmt --edition 2024 only on the changed .rs files |
| BASE-49 | pass | bash behaviour read by probes run here: `bash --init-file /dev/null -i` reads /etc/bash.bashrc; HISTCMD probe (empty line keeps it, subshell line raises it) |
| BASE-51 | pass | copies in qa-artifacts/TC2/red/, restored with cp, `cmp` printed nothing ("restored"); round 2: base script and DEBUG-form fixture swapped in from qa-artifacts/TC2/r2/, restored with cp, `cmp` printed nothing ("restored") |
| BASE-54 | pass | CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/TC2/target, logs in qa-artifacts/TC2 |
| BASE-56 | pass | no option or setting added; one `SpawnExtras` field the wiring needs |
| COST-1 | pass | same as BASE-5 |
| COST-3 | pass | no sleep loops; tests wait on the Notify condvar (`Wake::wait`) |
| COST-8 | pass | batched reads/edits; tests run in grouped commands |
| COST-16 | pass | outputs filtered to result lines; full log at qa-artifacts/TC2/final.log |
| COST-26 | pass | only `cargo test -p vr-term` and `cargo test -p vr-ide terminal`; one unrelated failure recorded as not mine after one rerun |
| COST-31 | pass | ## Failure cases (developer 1) covered by tests listed above; ## Self-review (part 1) |
| COST-37 | pass | warm shared target qa-artifacts/TC2/target reused |
| COST-39 | pass | test processes end with the test (Terminal drop kills the group); nothing left running |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | which shell/args get integration is decided in code (integration::inject, VS Code rules); empty vs. ran decided by the scripts and marks::Log |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | new files name only vr-ide, VS Code and generic paths (/home/u, /cfg/zsh); grep of the new files for host/user names: none |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | n-a | nothing removed in part 1 |
| USER-26 "when the user asks for something like VS Code, read VS Code's real values and behaviour from its official source and copy them; never invent; cite the source." | pass | ### VS Code source used in part 1 (terminalEnvironment.ts, shellIntegration-bash.sh, -rc/-env/-profile/-login.zsh, markNavigationAddon.ts) and part 2 (decorationStyles.ts, date.ts, terminalColorRegistry.ts, terminalIcons.ts, terminalStrings.ts, terminalActions.ts, markNavigationAddon.ts, xterm.js DomRendererRowFactory.ts, terminalConfiguration.ts in qa-artifacts/TC2/vscode); deviations listed as D? (TC2) with reasons; round 2: bash-preexec __bp_in_prompt_command / __bp_trim_whitespace copied (bash-preexec.sh:296-313, 118-123), VS Code __vsc_prompt* test (shellIntegration-bash.sh:415) and hook-only bash-preexec branch (430-438); the command-count check is a D? (TC2) where VS Code has no check |
| BASE-55 | pass | the gutter, hover and exited banner exist at 80x24 and 40x12 (snapshots render_exited_terminal_80x24 / _40x12, tests in crates/vr-ide/src/terminal_marks_tests.rs); the banner forms fit width-3 |
| COST-5 | pass | nothing left running: every background test run ended (no PTY children, no servers) |
| COST-10 | pass | related set = `cargo test -p vr-ide terminal` 255 passed, `-p vr-ide snapshot` 64 passed, `-p vr-term` all green, `-p vr-ide terminal_marks` 8 passed, `cargo check --workspace --all-targets` exit 0 (qa-artifacts/TC2/p3-final.log) |
| COST-15 | pass | snapshots generated once with INSTA_UPDATE=new after the code was final; 16 accepted by name in ### Snapshots changed |
| GOLDEN-1 | pass | every changed snapshot listed with the reason in ### Snapshots changed (no .png goldens) |
| REAL-3 | pass | density and hierarchy copy VS Code's terminal: 1-column gutter, circle / filled circle / error glyphs, hover under the mark (decorationStyles.ts, terminalIcons.ts) |
| REAL-4 | pass | colours are VS Code's terminalCommandDecoration values, success #1B81A8, error #F14C4C, default white at 25 percent; no gradient, glow or decoration; minimal density: one gutter column, accents only for success and failure |
| REAL-6 | pass | hover and banner words are VS Code's (terminalStrings.ts, date.ts), en and vi; no marketing text |
| REAL-8 | pass | the hover shows "{n} secs ago" / duration text, never a key or id |
| REAL-11 | pass | the gutter is 1 column and only exists with shell integration; a shell without it keeps the whole width (test a_shell_without_integration_keeps_the_whole_width) |
| REAL-13 | pass | marks keep 3:1 on the terminal background in the theme (theme::tests::terminal_command_marks_keep_the_non_text_floor) |
| EASE-1 | pass | no main task got slower: typing, selection and mouse act on the cells exactly as before (grid_mouse maps the gutter column to the first cell column) |
| EASE-3 | pass | jumping between commands is one key each way (ctrl+up / ctrl+down) and in the palette; no hidden action |
| EASE-4 | pass | a failed command shows its exit code in the hover and the failed glyph is a shape (x), not colour only |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | ctrl+up = terminal.scroll_to_prev_command, ctrl+down = terminal.scroll_to_next_command, only in [terminal] (crates/vr-config/defaults/keymap.toml); the editor's ctrl+up/down live in [editor], another context, as ctrl+n / ctrl+w; not a desktop key; app_tests one-key-per-command green; table in docs/keymap.md |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | README one line, docs/usage.md and docs/keymap.md rows in plain words, no decision IDs |

n-a: BASE-7 (no commit by the developer) · BASE-8, BASE-17 (no dependency or toolchain change; tempfile already a dev-dependency) · BASE-10, COST-4, COST-9 (merged rules) · BASE-11, BASE-12, BASE-13, BASE-50 (worked only in the own worktree, deleted nothing) · BASE-18 (no sub-agents started) · BASE-20 (nothing removed) · BASE-21, BASE-41 (no secrets or credentials involved) · BASE-22 (new env names follow VS Code's pattern with the VR_IDE_ prefix: VR_IDE_INJECTION, VR_IDE_SHELL_LOGIN, VR_IDE_USER_ZDOTDIR) · BASE-23 (one entry path: local shell start; SSH tabs have no integration, D? noted) · BASE-26, BASE-28, BASE-39, BASE-43, BASE-44, BASE-47, BASE-53 (no rewrite, third-party code, schema, access rule, fake, computed value or stored value) · BASE-27, BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-48 (no shared data, browser, container, other system or outward write) · BASE-35, BASE-52 (leader rules) · BASE-36 (single app) · BASE-37, BASE-46 (no runtime defect fix, no qc walk) · BASE-42 (no test settings change) · BASE-45 (no AC-n in the brief) · COST-2 (own role: tests only) · COST-6, COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-7 (no API/DOM data) · COST-11 (no e2e) · COST-12, COST-14, COST-17, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules) · COST-13 (no throwaway scripts besides the qa-artifacts copies) · COST-18 (no full-suite run) · COST-23 (no run over ~10 min) · COST-25 (flood test bounded: 200 000 short lines, 120 s cap) · COST-28 (no flake: 4 green reruns after the race fixes) · COST-30 (reviewer rule) · COST-38 (profile build_mode per-task as the brief's Commands line runs tests)

### Files of part 1 (listed in ## Files below)
crates/vr-term/src/lib.rs
crates/vr-term/src/types.rs
crates/vr-term/src/marks.rs
crates/vr-term/src/snapshot.rs
crates/vr-term/src/terminal.rs
crates/vr-term/src/integration.rs
crates/vr-term/src/shell/vr-ide.bash
crates/vr-term/src/shell/zsh/zshenv
crates/vr-term/src/shell/zsh/zprofile
crates/vr-term/src/shell/zsh/zshrc
crates/vr-term/src/shell/zsh/zlogin
crates/vr-term/tests/marks.rs
crates/vr-term/tests/shell_integration.rs
crates/vr-term/tests/common/mod.rs
crates/vr-term/tests/withheld.rs
crates/vr-ide/src/commands/terminal.rs


## Part 2 (developer 3)
### Progress
- Read: brief, notes, board row, D-UX4-11/19/26, VS Code copies; fetched two more official sources into qa-artifacts/TC2/vscode/: xterm.js `src/browser/renderer/dom/DomRendererRowFactory.ts` (bold-bright after the inverse swap) and VS Code `terminalConfiguration.ts` (`drawBoldTextInBrightColors` default true).
- Items 5-10 coded (TermTab gutter/commands/hover, marks + hover + i18n, theme tokens, bold in bright, exited line, jump commands + keys + docs). `cargo check --workspace --all-targets`: exit 0 (one unused import, removed). rustfmt on changed .rs files. Tests running.
- Leader context check: progress written here. Items 5-10 done in code; item 11 (test results, red proofs, snapshots accept, notes tables) left.
- Running (background): `run-heavy.sh cargo test -p vr-ide terminal|theme|app_tests|snapshot|i18n` + `cargo test -p vr-config`, logs in qa-artifacts/TC2/p2-{terminal,theme,app,snap,i18n,config}.log.

### Files so far (part 2)
README.md
crates/vr-config/defaults/keymap.toml
crates/vr-config/tests/config.rs
crates/vr-ide/src/app.rs
crates/vr-ide/src/commands/terminal.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-ide/src/lib.rs
crates/vr-ide/src/place_table.rs
crates/vr-ide/src/theme.rs
crates/vr-ide/src/theme/palette.rs
crates/vr-ide/src/ui/terminal_view.rs
crates/vr-ide/src/terminal_marks_tests.rs (new)
docs/keymap.md
docs/usage.md

### What part 2 built (for a continuing developer)
- commands/terminal.rs: TermTab `marks` (from `Terminal::shell_integration()`), `pub commands`, `pub mark_hover`; `refresh()` uses `snapshot_marked`; `gutter()`, `scroll_to_command(up)`, cfg(test) `show_commands`; `cells_area(Option<&TermTab>, Rect)` used by `fit`, `fit_slot`, the held-drag clamp in `handle_mouse`, and `grid_mouse` (gutter column: Moved over a mark sets `mark_hover`, other events act on the first cell column); `TerminalPanel::clear_mark_hover()` called at the start of `App::route_mouse` (app.rs); commands `terminal.scroll_to_prev_command` / `_next_command` (focus slot, else panel's active tab).
- ui/terminal_view.rs: `render_marks` (○ pending/running term_mark_default, ● success, × failed = VS Code circle / circle-filled / error-small; current jump target = terminal_bg on focus colour), `render_mark_hover` (row under the mark, above on the last row, cut to width, theme.popup), `command_hover`, `from_now`, `duration_text` (VS Code date.ts words; literal i18n keys for the scanner), banner = reversed " * " badge (terminal_bg on terminal_fg) + text in terminal colours (formatMessageForTerminal), forms fitted to width-3; style_with: bold + base colour 0-7 → `AnsiPalette::bold_colour`, applied to the colour the text is drawn in (post-inverse, as xterm.js).
- theme: `term_mark_default/success/error` (#1B81A8, #F14C4C, white blended on the bg from alpha 0x40 up to 3:1); test `theme::tests::terminal_command_marks_keep_the_non_text_floor`.
- Keys: [terminal] ctrl+up / ctrl+down (keymap.toml; editor's ctrl+up/down are in [editor], a different context, same pattern as ctrl+n/ctrl+w → no clash; not a desktop key); vr-config tests KNOWN + terminal repeats list updated; place_table Any; i18n en/vi; docs/keymap.md rows, docs/usage.md lines, README one line.
- D? (TC2) failed mark glyph `×` (VS Code `error-small`) instead of part-1 plan's `●` in red: closer to VS Code and not colour-only.
- Expected snapshot changes (to accept by name after the run): render_exited_terminal_80x24, render_exited_terminal_40x12, the ssh_lost_* banners in terminal_full_tests, render_palette_terminal_commands_80x24 (two new commands).

### Part 2 status at hand-over (developer 3, context limit)
- Tree compiles (last `cargo test -p vr-ide --lib -- terminal_marks_tests render_terminal_panel` built it after the final edits).
- Green: all 8 `terminal_marks_tests` (bold_base_colours_draw_in_their_bright_pair, marks_sit_in_a_gutter_left_of_the_cells_on_their_prompt_rows, a_shell_without_integration_keeps_the_whole_width, a_mark_shows_its_hover_and_the_gutter_never_shifts_the_cells, the_hover_of_a_mark_on_the_last_row_goes_above_and_stays_inside, hover_words_follow_vs_code, ctrl_up_and_ctrl_down_scroll_from_command_to_command, the_exited_line_starts_with_vs_codes_badge); `theme` 26/0 incl. theme::tests::terminal_command_marks_keep_the_non_text_floor; `app_tests` 35/0; `i18n` 34/0; `vr-config` all green after adding `changes.review` to KNOWN and KEYSET_V2 in crates/vr-config/tests/config.rs (those 3 config tests failed on the base: changes.review missing from the tables).
- Expected snapshot changes (banner badge, palette lists the two new commands), `.snap.new` files present: render_exited_terminal_80x24, render_exited_terminal_40x12, render_palette_terminal_commands_80x24, ssh_lost_reconnecting_full_en_80x24. The other ssh_lost_* snapshots (terminal_full_tests::snapshot_ssh_lost_banner_and_reconnect_status stops at the first) will also change. No `cargo insta` on this machine: generate all with `INSTA_UPDATE=new INSTA_FORCE_PASS=1 cargo test -p vr-ide --lib -- render_exited_terminal render_palette_terminal_commands snapshot_ssh_lost`, review each diff (only the banner row gets ` * ` / the palette gets 2 rows), then `mv X.snap.new X.snap` per file and list the names.
- not mine: terminal_tests::render_terminal_panel (40x12) — the welcome tip row is missing vs the stored snapshot (welcome.rs tip rule from commits f99656fb / 7ad2b025, snapshot not updated there); failed twice; I deleted its .snap.new. Leave for the leader / welcome task.
- Left (item 11): snapshot accept above; rerun `cargo test -p vr-ide terminal` and `snapshot` once; red proofs (copy file to qa-artifacts/TC2/red/ first, cp back + cmp): e.g. drop `fg != f.inverse` → bold_base_colours... fails; `cells_area` returning `area` → marks_sit... fails (PTY width); remove the gutter branch in grid_mouse → a_mark_shows_its_hover... fails; `mark_default` start alpha only (no lift) → terminal_command_marks_keep_the_non_text_floor fails. Then ## Self-review, ## Rule compliance table for the whole TC2 (start from the part-1 table; add REAL/EASE/GOLDEN rows, USER-5 "ctrl+up/ctrl+down only in [terminal]; editor's ctrl+up/down are another context, as ctrl+n/ctrl+w; not a desktop key; app_tests one-key-per-command green", USER-25 docs lines, USER-26 citations: decorationStyles.ts, date.ts, terminalColorRegistry.ts, terminalIcons.ts, terminalStrings.ts, terminalActions.ts, markNavigationAddon.ts, xterm.js DomRendererRowFactory.ts, terminalConfiguration.ts), run `$TEAM_BIN/rule-checks.sh notes-table`, ## Files, DONE.
- Files (add to part 1's list): README.md, crates/vr-config/defaults/keymap.toml, crates/vr-config/tests/config.rs, crates/vr-ide/src/app.rs, crates/vr-ide/src/commands/terminal.rs, crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml, crates/vr-ide/src/lib.rs, crates/vr-ide/src/place_table.rs, crates/vr-ide/src/theme.rs, crates/vr-ide/src/theme/palette.rs, crates/vr-ide/src/ui/terminal_view.rs, crates/vr-ide/src/terminal_marks_tests.rs (new), docs/keymap.md, docs/usage.md, plus the accepted .snap files.
- Nothing left running (all test runs ended).


### Snapshots changed (accepted by `mv .snap.new .snap`, each diff read)
- vr_ide__terminal_full_tests__ssh_lost_{offline,reconnecting}_full_{en,vi}_{80x24,160x48}.snap (8) and vr_ide__terminal_full_tests__ssh_lost_strip_{en,vi}_{80x24,160x48}.snap (4): only the exited-line row, now starting with the ` * ` badge.
- vr_ide__terminal_tests__render_exited_terminal_80x24.snap: banner row gets ` * `.
- vr_ide__terminal_tests__render_exited_terminal_40x12.snap: banner row gets ` * ` and the 40-wide form shortens to `exited 3 · Enter · ctrl+w` (width forms, 4 extra cells); the welcome tip row also disappears (X5 change, same as the known red below).
- vr_ide__terminal_tests__render_palette_terminal_commands_80x24.snap: two new rows "Terminal: Scroll to Next Command ctrl+down" and "Terminal: Scroll to Previous Command ctrl+up"; the list is cut two rows earlier at the bottom.
- known-red fixed: render_terminal_panel (X5 tip row): vr_ide__terminal_tests__render_terminal_panel_40x12.snap; the diff was only the `Tip  ctrl+f  Find in file or project` row (no banner there).
- No snapshot of a terminal without shell integration changed except the banner rows above (cells geometry unchanged).

## Part 2 red proofs (BASE-51; copies in qa-artifacts/TC2/red/p3/, restored with cp, `cmp` clean)
- ui/terminal_view.rs: `&& fg != f.inverse` removed → terminal_marks_tests::bold_base_colours_draw_in_their_bright_pair FAILED.
- commands/terminal.rs: `cells_area` gutter forced to 0 → terminal_marks_tests::marks_sit_in_a_gutter_left_of_the_cells_on_their_prompt_rows FAILED.
- commands/terminal.rs: `grid_mouse` no longer sets `mark_hover` → terminal_marks_tests::a_mark_shows_its_hover_and_the_gutter_never_shifts_the_cells FAILED.
- theme/palette.rs: alpha lift removed (`MARK_DEFAULT_ALPHA..=MARK_DEFAULT_ALPHA`) → theme::tests::terminal_command_marks_keep_the_non_text_floor FAILED.

## Self-review
- Gutter: exists only when the shell was started through the integration (`TermTab::gutter`); `cells_area` is used in fit, fit_slot, the held-drag clamp and grid_mouse, so cell geometry is unchanged for terminals without it (test a_shell_without_integration_keeps_the_whole_width; snapshots of those terminals changed only at the banner row).
- Banner width forms at 40x12: fitted to width-3 (snapshot render_exited_terminal_40x12 shows the short form, nothing cut).
- Hover row at the last row goes above the mark and stays inside (test the_hover_of_a_mark_on_the_last_row_goes_above_and_stays_inside).
- Forged marks only change the gutter (part 1). Bold in bright follows xterm.js after the inverse swap (test bold_base_colours_draw_in_their_bright_pair).
- Fixed in this round: crates/vr-config/tests/config.rs tables lacked `changes.review` (3 red config tests on the base); keys added for the two new commands.
- Known not-mine red now fixed here by the leader's request: render_terminal_panel (X5 tip row).
- zsh scripts are proven only by the args/env unit test (zsh not installed here; D? in part 1).
- Rustfmt: `rustfmt --edition 2024 --check` on the changed .rs files reports no diff in them (it reports commands/mod.rs, a file this task does not change).

## Files
README.md
crates/vr-config/defaults/keymap.toml
crates/vr-config/tests/config.rs
crates/vr-ide/src/app.rs
crates/vr-ide/src/commands/terminal.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-ide/src/lib.rs
crates/vr-ide/src/place_table.rs
crates/vr-ide/src/theme.rs
crates/vr-ide/src/theme/palette.rs
crates/vr-ide/src/ui/terminal_view.rs
crates/vr-ide/src/terminal_marks_tests.rs
docs/keymap.md
docs/usage.md
crates/vr-term/src/lib.rs
crates/vr-term/src/types.rs
crates/vr-term/src/marks.rs
crates/vr-term/src/snapshot.rs
crates/vr-term/src/terminal.rs
crates/vr-term/src/integration.rs
crates/vr-term/src/shell/vr-ide.bash
crates/vr-term/src/shell/zsh/zshenv
crates/vr-term/src/shell/zsh/zprofile
crates/vr-term/src/shell/zsh/zshrc
crates/vr-term/src/shell/zsh/zlogin
crates/vr-term/tests/marks.rs
crates/vr-term/tests/shell_integration.rs
crates/vr-term/tests/common/mod.rs
crates/vr-term/tests/withheld.rs
crates/vr-term/tests/env.rs
crates/vr-term/tests/fixtures/bash-preexec/bash-preexec.sh
crates/vr-term/tests/fixtures/bash-preexec/LICENSE.md
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_offline_full_en_160x48.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_offline_full_en_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_offline_full_vi_160x48.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_offline_full_vi_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_reconnecting_full_en_160x48.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_reconnecting_full_en_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_reconnecting_full_vi_160x48.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_reconnecting_full_vi_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_strip_en_160x48.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_strip_en_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_strip_vi_160x48.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_full_tests__ssh_lost_strip_vi_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_exited_terminal_40x12.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_exited_terminal_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_palette_terminal_commands_80x24.snap
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_terminal_panel_40x12.snap

## Fix round 1
### Progress
- Read review_TC2.md, brief, D-UX4-28/29; fetched VS Code commandDetectionCapability.ts (official raw.githubusercontent.com/microsoft/vscode/main, copy in qa-artifacts/TC2/vscode/): `handlePromptStart` only moves `promptStartMarker` of the same `_currentCommand`; a new command object is made only in `handleCommandFinished`.
- Vendored bash-preexec (official raw.githubusercontent.com/rcaloras/bash-preexec/master, commit 5ae4758c, identical to the reviewer's copy) + its MIT LICENSE.md as test fixture crates/vr-term/tests/fixtures/bash-preexec/.
- Originals copied to qa-artifacts/TC2/r1/ before edits.
- Tests written first (marks unit, integration unit, real-bash, env, vr-ide marks tests); red run on the unfixed code: every new test failed for the finding's reason (logs qa-artifacts/TC2/r1/red.log, red2.log; details in ### Red proof (round 1)).
- Fixes 1-6 coded; rustfmt on changed .rs files; related tests running (logs qa-artifacts/TC2/r1/g-*.log).
- Final run green (below); nothing left running.

### Per finding (review_TC2.md)
1. MAJOR repeated A — fixed. crates/vr-term/src/marks.rs `apply`: an `A` while the prompt is still being stamped (no `B` since the last `A`) is the same prompt and keeps stamping; an `A` after a prompt whose command never ran (no `C`, no `D`) marks that record `empty` (no mark) and starts a new one; a prompt with `C` but no `D` stays Running. Source: VS Code commandDetectionCapability.ts `handlePromptStart` (moves the start of `_currentCommand`; a new command only in `handleCommandFinished`), copy in qa-artifacts/TC2/vscode/. Tests: marks.rs `an_a_inside_a_prompt_is_the_same_prompt` (`A A B C D;0`, `A A B B C D;0` → one Success record), `a_prompt_drawn_again_leaves_no_mark_on_the_old_one` (`A B A B C D;0` → first none, second Success); `nested_and_stray_marks_change_only_the_newest_prompt` renamed `stray_marks_change_only_the_newest_prompt` (its old "each A is its own prompt" half was the defect); `the_log_keeps_at_most_its_cap` now feeds `A C` pairs. Real bash: tests/shell_integration.rs `bash_marks_commands_under_a_venv_style_prompt_and_a_redrawn_prompt` (`PS1="(venv) $PS1"` → Success / Failed(1) on the venv row, ctrl+up target found; `ls a` Tab Tab redraw → old row no mark, new row Pending then Success). Red: both unit tests failed (Pending instead of Success; Some(Pending) instead of None), the real-bash test failed at the venv row (`Pending` after `false`).
2. MAJOR bash-preexec — fixed. crates/vr-term/src/shell/vr-ide.bash: VS Code's branch copied — with `bash_preexec_imported` set, `precmd_functions+=(__vr_ide_prompt_cmd)` and `preexec_functions+=(__vr_ide_preexec_only)`, PROMPT_COMMAND and the DEBUG trap untouched; else the trap / PROMPT_COMMAND path as before. `__vr_ide_is_prompt_command`: the first command of any line of any `${PROMPT_COMMAND[@]}` entry (and `__vr_ide_prompt*`) is not the user's command. The subshell-only line check (HISTCMD rose) moved from the DEBUG trap into `__vr_ide_command_complete`, so it works on both paths (C then D;status). Tests (real bash 5.3.9 pty): `bash_with_bash_preexec_marks_only_the_users_commands` (vendored bash-preexec from HOME/.bashrc; 3 empty Enters no mark, `false` Failed(1), `(exit 3)` Failed(3), PROMPT_COMMAND and trap hold no `__vr_ide`, the user's precmd/preexec hooks run), `bash_ignores_prompt_command_entries_added_later` (an rc that puts its own entry in front of PROMPT_COMMAND at the first prompt, no bash-preexec). Red: preexec test failed with Success marks on the empty lines (bash ≥5.3 `__bp_precmd_invoke_cmd "$_"`); late-entry test showed Success marks on the empty lines. Not runnable here: bash-preexec's bash < 5.3 form (it picks it by BASH_VERSINFO, readonly; this machine has bash 5.3.9 only) — D? (TC2): the bash-preexec branch does not depend on that form (vr-ide installs no trap there), and the subshell check is in precmd, so the < 5.3 `(exit 3)` gap is closed by the same code; QC on a bash 5.0-5.2 machine can run the same test.
3. minor keys without marks — fixed per D-UX4-28. crates/vr-ide/src/commands/terminal.rs: `needs_marks(cmd)`; `handle_key` skips a `[terminal]` binding of those commands when the tab has no marks, so the key goes to the program; `scroll_to_command` does nothing on such a tab (palette). Doc comments updated; docs/keymap.md rows (moved from above the `# Keymap` title into the global table, where they had landed by mistake) and the `[terminal]` paragraph, docs/usage.md line. vr-term `Terminal::scroll_to_command` keeps VS Code's behaviour (with marks but no command yet it goes to the top, as markNavigationAddon.ts). Test: terminal_marks_tests.rs `without_marks_ctrl_up_and_ctrl_down_go_to_the_program` (/bin/sh tab: palette command leaves scroll 0 after 60 lines; `cat -v` shows `^[[1;5A^[[1;5B`; no command ran). Red: `the view stays` left 54 right 0.
4. minor 40-column verbs — fixed per D-UX4-29. crates/vr-ide/src/ui/terminal_view.rs: a fourth form `terminal.exit_tight` between mid and short (en ` exited {code} · Enter restart · {close_key}` 34 cells; vi ` thoát {code} · Enter chạy lại · {close_key}` 34 cells) in crates/vr-ide/src/i18n/{en,vi}.toml. D? (TC2): no form with both verbs fits 37 cells (`exited 3 · Enter restart · ctrl+w close` is 40); the tight form keeps the less obvious verb ("restart") and the close key. Test: `the_exited_line_starts_with_vs_codes_badge` asserts "restart" at 80 and 40. Red: failed at 40 (`exited 3 · Enter · ctrl+w`). Snapshot changed: vr_ide__terminal_tests__render_exited_terminal_40x12.snap (only the banner row: `exited 3 · Enter restart · ctrl+w`).
5. minor relative folder — fixed. crates/vr-term/src/integration.rs `inject`: `std::path::absolute(dir)`, `None` (plain shell) when it fails; `private_dir` creates the folder 0700 and sets an existing one (and the zsh folder) to 0700. Tests: `a_relative_folder_is_made_absolute_or_the_shell_starts_plain` (relative path → absolute `--init-file` and ZDOTDIR; `""` → None), `a_folder_that_exists_is_made_private` (0755 folders → 0700). Red: init-file path stayed relative (`.tmpHWT4LY/si/vr-ide.bash`); mode 493 (0755) instead of 448.
6. minor VR_IDE_* leak — fixed. crates/vr-term/src/integration.rs `ENV` (VR_IDE_INJECTION, VR_IDE_SHELL_LOGIN, VR_IDE_USER_ZDOTDIR, VR_IDE_ZDOTDIR, VR_IDE_PROFILE_INITIALIZED, VR_IDE_LOGIN_INITIALIZED, VR_IDE_SHELL_INTEGRATION) removed in `Terminal::spawn_with` (crates/vr-term/src/terminal.rs) before the caller's and the injection's own variables are added. D? (TC2): only the integration's variables are removed, not every `VR_IDE_*` — VR_IDE_CONFIG_DIR / VR_IDE_STATE_DIR are user settings a nested vr-ide should keep, VR_IDE_ASKPASS_* are passed explicitly by the caller. Tests: tests/env.rs `outer_terminal_and_integration_variables_are_removed_but_explicit_ones_win` (set in the parent → unset in the shell), integration.rs `every_variable_the_scripts_set_is_kept_from_child_shells` (every VR_IDE_ name in the five scripts is in ENV). Red: env test failed `want VR_IDE_INJECTION=unset`; ENV test red by mutation (VR_IDE_ZDOTDIR dropped → "VR_IDE_ZDOTDIR is not in ENV"; restored from qa-artifacts/TC2/r1/integration.rs.final, `cmp` clean).

### New states (round 1)
- bash-preexec branch (vr-ide.bash): quit/cancel — the hooks live in bash-preexec's arrays, ctrl+C at a prompt runs precmd → bare D (no mark); a user's rc that loads bash-preexec twice: bash-preexec's own guard, vr-ide's script guard (`VR_IDE_SHELL_INTEGRATION`); a tool that changes PROMPT_COMMAND later: untouched by vr-ide on this path. Test: bash_with_bash_preexec_marks_only_the_users_commands.
- `empty` set on an abandoned prompt (marks.rs): a later `D` for it cannot come (current moved on); a forged `A` from program output only hides the mark of a prompt that never ran. Tests: marks.rs above.

### Commands run (round 1, final code; logs qa-artifacts/TC2/r1/)
- `run-heavy.sh cargo test -p vr-term --no-fail-fast` (g-term.log, after the two test-side fixes rerun as g-shell.log): lib 54 passed; every test binary ok; shell_integration 8 passed, 3 runs in a row (g-shell.log).
- `run-heavy.sh cargo test -p vr-ide --lib -- terminal`: 256 passed, 0 failed, 1 ignored (g-ide-terminal2.log; includes terminal_marks_tests 10/10).
- `-- snapshot`: 64 passed (g-snap2.log); `-- i18n`: 34 passed; `cargo test -p vr-config`: 42 + 28 + 8 passed.
- `run-heavy.sh cargo check --workspace --all-targets`: exit 0, no warnings (g-check.log).
- Two test-side mistakes found on the first green run and fixed (venv test took the redrawn row for the old one; preexec test read the mark before its D came — now waits for the next prompt).
- rustfmt --edition 2024 on the changed .rs files only. No leftover temp folder in crates/vr-term.

### Files (round 1; all also in ## Files)
crates/vr-term/src/marks.rs
crates/vr-term/src/integration.rs
crates/vr-term/src/terminal.rs
crates/vr-term/src/shell/vr-ide.bash
crates/vr-term/tests/shell_integration.rs
crates/vr-term/tests/env.rs
crates/vr-term/tests/fixtures/bash-preexec/bash-preexec.sh (new, vendored, MIT, rcaloras/bash-preexec master 5ae4758c)
crates/vr-term/tests/fixtures/bash-preexec/LICENSE.md (new)
crates/vr-ide/src/commands/terminal.rs
crates/vr-ide/src/ui/terminal_view.rs
crates/vr-ide/src/i18n/en.toml
crates/vr-ide/src/i18n/vi.toml
crates/vr-ide/src/terminal_marks_tests.rs
crates/vr-ide/src/snapshots/vr_ide__terminal_tests__render_exited_terminal_40x12.snap
docs/keymap.md
docs/usage.md

### Rule table
The ## Rule compliance table above still applies, with round-1 evidence: EASE (venv/conda marks and jumps work; keys reach the program without marks; 40-column verbs), USER-26 (commandDetectionCapability.ts and the bash_preexec_imported branch of shellIntegration-bash.sh copied and cited), BASE-3 (red-first per finding above), BASE-51 (one mutation, restored, cmp clean), COST-15 (one snapshot, accepted by name), BASE-28 (third-party code: bash-preexec vendored only as a test fixture with its MIT licence).

### Status (round 1)
- All six findings fixed, tested and red-proven (above); nothing left; no command running.

DONE TC2

## Fix round 2
### Progress
- Read review_TC2.md `## Re-check R1`, bash-preexec.sh (`__bp_in_prompt_command` 296-313, `__bp_trim_whitespace` 118-123, `__bp_install_prompt_command` 506-536), VS Code shellIntegration-bash.sh 404-500. Originals copied to qa-artifacts/TC2/r2/ (vr-ide.bash.base, shell_integration.rs.base).
- Probe (bash 5.3.9 -i, qa-artifacts/TC2/r2/in1): the prompt's `\#` read with `${f@P}` stays the same on an empty line, a comment line and while `history -n` reads lines; it grows by one for `(exit 3)`, ` (exit 4)`, `echo a; echo b` and a three-line `if`. HISTCMD grows on the comment line and whenever `history -n` reads lines.
- Tests written first (5 real-bash tests, crates/vr-term/tests/shell_integration.rs); red run on 9338d9a3's script (qa-artifacts/TC2/r2/red2.log): 4 failed for the finding's reason, 1 green on the base (bash-preexec 5.3 PS0 form; kept as a guard). Script change coded from a scratch copy (qa-artifacts/TC2/r2/vr-ide.bash.new) and copied in.

### Per finding (review_TC2.md `## Re-check R1` → `### New findings`)
1. MAJOR empty Enter after a history-reading hook — fixed, another way than the suggested snapshot (D? (TC2) below). crates/vr-term/src/shell/vr-ide.bash: the subshell-only check no longer compares HISTCMD; it compares bash's command number, the prompt's `\#`, read with `${__vr_ide_count_prompt@P}` (`__vr_ide_read_count`) at the start of `__vr_ide_precmd` and kept as `__vr_ide_count_seen` after it. `\#` grows only when bash's reader runs a command line (a subshell-only line too) and never for an empty or comment-only line; `history -n`, `history -r` and every PROMPT_COMMAND / precmd hook leave it as it is (probe in Progress), so the order of the user's hooks no longer matters in either branch. Bash < 4.4 has no `@P`: the count stays 0 there and a subshell-only line gets no mark (VS Code's behaviour: it has no subshell check at all).
   - Why not the snapshot: with bash-preexec, `__bp_install_prompt_command` (bash-preexec.sh:506-536) makes PROMPT_COMMAND `__bp_precmd_invoke_cmd "$_"` + the user's entries + `__bp_interactive_mode`, so a user's `PROMPT_COMMAND='history -a; history -n'` runs after every precmd_functions hook. A snapshot first in precmd_functions cannot see the lines that hook read after vr-ide's baseline; they show up as growth at the next prompt. Test `bash_shared_history_in_prompt_command_with_bash_preexec_leaves_empty_lines_unmarked` proves it: on 9338d9a3 the second empty line (row 3) got a Success mark.
   - Tests (real bash 5.3.9 pty; `echo one`, another tab appends to HISTFILE, two empty Enters, another append, one empty Enter, `(exit 3)`): `bash_shared_history_in_prompt_command_leaves_empty_lines_unmarked` (plain branch, the reviewer's case), `bash_shared_history_in_a_precmd_hook_leaves_empty_lines_unmarked` (bash-preexec, hook in precmd_functions before vr-ide's), `bash_shared_history_in_prompt_command_with_bash_preexec_leaves_empty_lines_unmarked` (bash-preexec, hook in PROMPT_COMMAND). Each asserts the three empty lines have no mark, `echo one` Success, `(exit 3)` Failed(3). Red on 9338d9a3 (r2/red2.log): all three failed with `left: Some(Success) right: None` (rows 2, 2 and 3).
2. MAJOR PROMPT_COMMAND prefix rule — fixed. `__vr_ide_is_prompt_command` (prefix match) removed; `__vr_ide_trim_whitespace` + `__vr_ide_in_prompt_command` are bash-preexec's `__bp_trim_whitespace` (bash-preexec.sh:118-123) and `__bp_in_prompt_command` (bash-preexec.sh:296-313) with the names changed and `builtin` added: `IFS=$'\n;'`, `read -rd '' -a` of `${PROMPT_COMMAND[*]}`, each part trimmed, exact match. `__vr_ide_preexec` first applies VS Code's own test (`$BASH_COMMAND == __vr_ide_prompt*`, shellIntegration-bash.sh:415 `__vsc_prompt*`), then the bash-preexec rule only on the DEBUG trap path; in the bash-preexec branch (`__vr_ide_bash_preexec=1`, set next to `precmd_functions+=`) it relies on bash-preexec, which filters with `__bp_in_prompt_command "${BASH_COMMAND:-}"` (bash-preexec.sh:363) before it calls preexec_functions (:377), as VS Code does (shellIntegration-bash.sh:430-438 adds its hooks and nothing else).
   - Tests (`cat` with a `cat /dev/null` entry must be Running while it waits, then Success after ctrl+D; `history | wc -l` twice with a `history -a` entry and HISTCONTROL=ignoredups must be Success twice; the empty line before stays unmarked): `bash_marks_commands_that_start_like_a_later_prompt_command_entry` (entries put in front of PROMPT_COMMAND at the first prompt, the reviewer's case), `bash_with_bash_preexec_marks_commands_that_start_like_a_prompt_command_entry` (same entries in the rc's PROMPT_COMMAND with bash-preexec). Red on 9338d9a3: the first failed (`cat` stayed Pending: `not reached: [CommandMark { row: 1, state: Pending ..}]`); the second was green on the base (bash 5.3 runs bash-preexec's PS0 form and the old HISTCMD check covered the rest) and stays as the guard for the bash-preexec branch.
   - A command typed exactly as a PROMPT_COMMAND entry (`history -a` typed alone) gets no C from the trap, as in bash-preexec; the command count then gives it C and D;status at the prompt, so it still gets its mark.

### D? (TC2) round 2
- Finding 1 fixed with the command number `\#` instead of a HISTCMD snapshot (reasons above). It also stops two HISTCMD mistakes seen in the probe: a comment-only line and a whitespace-only line raised HISTCMD and would have been marked Success.
- Bash 5.0-5.2 (not on this machine; read from the source): plain branch — PROMPT_COMMAND may be a string (5.0) or an array; `${PROMPT_COMMAND[*]}` reads both, `@P` exists since 4.4, `\#` is bash's `current_command_number`, counted the same way. bash-preexec branch — bash-preexec uses its DEBUG form there (bash-preexec.sh:465-469); its trap filters prompt commands (:363) and passes the user's commands to preexec_functions, where `__vr_ide_preexec` now does not filter again, so `history` / `echo` typed alone are marked; a subshell-only line runs no DEBUG trap in the parent (functrace is opt-in, :449-452), so its C comes from the command count at the next prompt; history reads by any hook do not change the count. Experiment below runs the DEBUG form on bash 5.3.
- Experiment (BASE-51): bash-preexec's DEBUG form (the one bash 5.0-5.2 get) forced on bash 5.3 by a copy of the fixture with line 465 set to `if false; then` (qa-artifacts/TC2/r2/bash-preexec.debug-form.sh). New script: the 5 bash-preexec / shared-history tests pass (r2/debug-form.log). 9338d9a3's script with the same fixture (r2/red-debug-form.log): 4 failed, among them `bash_with_bash_preexec_marks_commands_that_start_like_a_prompt_command_entry` (`cat` never Running: the old prefix rule dropped it, the reviewer's bash 5.0-5.2 point). Fixture and script restored with cp, `cmp` clean.

### New states (round 2)
- `__vr_ide_count` / `__vr_ide_count_seen` (command count at the last prompt): quit / ctrl+C at the prompt — no command read, count unchanged, bare D; an error halfway (a hook that fails or returns early) — the count is read in vr-ide's own precmd, no hook can change it; a second shell or tab — each shell has its own count, shared history files do not touch it; bash < 4.4 — count stays 0, no subshell C (as VS Code). No data or file is written. Tests: the five round-2 tests above plus round-1's `(exit 3)` checks.
- `__vr_ide_bash_preexec` flag: set once, in the bash-preexec branch only; a bash-preexec sourced by hand later leaves vr-ide on the DEBUG trap path with its own filter, as before.

### Commands run (round 2, final code; logs qa-artifacts/TC2/r2/)
- `run-heavy.sh cargo check --workspace --all-targets`: exit 0, no warnings (g-check.log).
- `run-heavy.sh cargo test -p vr-term --no-fail-fast`: lib 54 passed; every test binary ok; shell_integration 13 passed (g-term.log); shell_integration again 3 runs in a row 13/13 each (g-shell3.log) and once more after the experiment's restore (g-shell-final.log, 13 passed). zsh not installed here: the zsh test skips itself.
- `run-heavy.sh cargo test -p vr-ide terminal`: 256 passed, 0 failed, 1 ignored; 2 passed in the integration binary (g-ide.log).
- rustfmt --edition 2024 --check on crates/vr-term/tests/shell_integration.rs: clean. `bash -n` on the script: ok. grep for the removed names `__vr_ide_is_prompt_command`, `__vr_ide_histcmd` in the worktree: 0 hits.
- Nothing left running.

### Self-review (round 2)
- Round-1 fixes kept: marks.rs, integration.rs, terminal.rs, commands/terminal.rs, terminal_view.rs, i18n, docs untouched this round; all round-1 tests green (shell_integration 13/13 includes the venv/redraw and bash-preexec tests; vr-ide terminal 256 passed).
- The trap path still calls `__vr_ide_preexec_only` once per prompt cycle, so the here-string in `__vr_ide_in_prompt_command` runs once per command line, as in bash-preexec.
- Known limit (same as bash-preexec): a PROMPT_COMMAND entry with a compound command (`if …; then …; fi`) is split into parts that are not whole commands; its first command can then pass as a user command on an empty line. Not seen in common tools (history sync, direnv, starship, bash-preexec, git prompt).

### Files (round 2; all also in ## Files)
crates/vr-term/src/shell/vr-ide.bash
crates/vr-term/tests/shell_integration.rs

### Status (round 2)
- Both new majors fixed, tested and red-proven; round-1 findings 1-6 stay closed; nothing left running.

DONE TC2

## Paused
- 15:58 (QP1 + merge ux4, sonnet): copyright line added (vr-ide.bash:108, bash -n ok); merge team/ux4 auto for terminal.rs/terminal_view.rs, 6 snapshot conflicts (ssh_lost_strip_{en,vi}_{80x24,160x48}, render_exited_terminal_40x12, render_terminal_panel_40x12) hold the tc2 side with markers stripped by hand; check ok; vr-term all, vr-window 108 green; theme test terminal_command_marks_keep_the_non_text_floor fixed in theme/palette.rs (default mark from BAR.0, terminal bg is now the bar surface) — not re-run; INSTA_UPDATE=always regeneration cut mid-way. Next: rerun vr-ide terminal with INSTA_UPDATE=always, confirm only terminal snapshots both sides change were rewritten, rerun terminal/snapshot/vr-term/vr-window, rustfmt palette.rs, write ## Quick pass 1 + merge ux4, DONE. (Pause commit concluded the merge as-is.)
