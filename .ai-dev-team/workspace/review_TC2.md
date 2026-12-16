# Review TC2 — code + security + design QA (reviewer, opus)
Scope: `git diff 5478bd8b ddcbd583` (part 1) + `git show 499e0935` (part 2), worktree .worktrees/tc2. The merge f30a4382 was not reviewed.
Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-term/src/marks.rs:217-237 (with marks.rs:267 `row_seq`): a second `A` before `B` starts a new prompt, so bash prompts changed by a Python venv or conda show no result
Scenario: bash tab, `source venv/bin/activate`. activate sets `PS1="(venv) $PS1"` on top of the PS1 that is already wrapped. `__vr_ide_update_prompt` (vr-ide.bash:70-73) then wraps it a second time, giving `A (venv) A orig B B`. `apply` turns the outer A into record n, which stamps "(venv) ", and the inner A into record n+1, which stamps the rest. C and D then go to n+1. `row_seq` takes the first stamped cell on the row, which is n, and n stays Pending. Result: every command in the venv shows ○ and never ● or ×, there is no hover, and ctrl+up finds no target so it jumps to the top of the history. VS Code's script nests the same way, but its parser treats a repeated A as the same prompt and moves its start (commandDetectionCapability). The design note "each A is its own prompt" (test `nested_and_stray_marks_change_only_the_newest_prompt`) is not VS Code's behaviour. Second case: when readline redraws the prompt after a Tab completion list, it sends A again. The old prompt line keeps a stray ○ forever, because its record has no C or D.
Fix: in `apply(PromptStart)`, keep the current seq while `stamping` is true (an A with no B since the last A is the same prompt). When a new A arrives for a record that neither ran nor ended, set that record to `empty` so it shows no mark. Add marks.rs tests for `A A B C D;0` (row shows Success) and `A B A B C D;0` (the first row shows no mark). Optionally strip the old A/B wrappers from PS1 before wrapping again in vr-ide.bash.

[major] crates/vr-term/src/shell/vr-ide.bash:91 and 143-149: VS Code's bash-preexec branch was not copied, so every empty Enter gets a ● success mark (bash 5.3)
Scenario: the user's ~/.bashrc loads bash-preexec (atuin and others use it). Its current master (read in qa-artifacts/TC2-review/src/bash-preexec.sh, lines 465-535) does not install itself until the first prompt. On bash ≥5.3 it then puts `__bp_precmd_invoke_cmd "$_"` in front of `__vr_ide_prompt_cmd_original` in PROMPT_COMMAND. From the second prompt on, the first DEBUG trap fires on that command, and `__vr_ide_preexec` sees a BASH_COMMAND that does not start with `__vr_ide_prompt`. It sets `ran=1` and sends C, then the prompt sends `D;0`. Every empty Enter becomes a Success command and a jump target. On bash <5.3 vr-ide's trap becomes `__bp_original_debug_trap`, so a line that is only a subshell (`(exit 3)`) gets no mark. VS Code's shellIntegration-bash.sh (copy in qa-artifacts/TC2/vscode) checks `bash_preexec_imported`. When it is set, VS Code adds its hooks to `precmd_functions` / `preexec_functions` and leaves PROMPT_COMMAND and the DEBUG trap alone. This is a USER-26 gap and is not listed as a D? (TC2). This comes from reading the source. Running a pty bash to prove it was blocked by the permission system.
Fix: copy VS Code's `bash_preexec_imported` branch. Also treat any BASH_COMMAND that is one of the entries in `${PROMPT_COMMAND[@]}` as "not the user's command", not only `__vr_ide_prompt*`.

[minor] crates/vr-ide/src/commands/terminal.rs:2269 (vr-term terminal.rs:857): the doc says "a terminal whose shell marks no commands stays as it is", but it does not
Scenario: on an SSH tab, /bin/sh, fish, or an attached terminal, ctrl+up finds no commands. The index becomes -1, so the view jumps to the top of the history (`Nav::Top`), and the key never reaches the program. VS Code also scrolls to the top when there are no markers, but VS Code has Enter-based partial command detection in that case, and vr-ide has none.
Fix (pick one): fix the comment and the docs line, or do nothing when `!tab.marks` (one `if`). The user decides.

[minor] crates/vr-ide/src/ui/terminal_view.rs:510: at 40 columns the exited line loses its verbs
Scenario: render_exited_terminal_40x12 used to show `exited 3 · Enter restart · ctrl+w close`. With the 3-cell badge it now shows `*  exited 3 · Enter · ctrl+w`, so the user no longer sees what the two keys do (EASE).
Cost of each fix: (a) add a form `exited 3 · Enter restart · ctrl+w` that fits in 37 cells, about 4 lines plus a snapshot; (b) accept the shorter text (the user decides).

[minor] crates/vr-term/src/terminal.rs:386 / integration.rs:66, 83: a relative state folder starts bash without the user's rc
Scenario: if there is no HOME (vr-config falls back to `./.vr-ide`) or VR_IDE_STATE_DIR is relative, `install` writes the scripts relative to vr-ide's own working folder. bash, however, gets `--init-file .vr-ide/shell-integration/vr-ide.bash`, which it resolves against the shell's working folder (the workspace). bash cannot find the file and silently starts without ~/.bashrc. zsh's ZDOTDIR has the same problem. Also, a `shell-integration` folder that already exists is not checked or tightened to 0700.
Fix: in `inject`, make `dir` absolute with `std::path::absolute(dir)`. If that fails, return None so the shell starts plain.

[minor] crates/vr-term/src/shell/zsh/zprofile:6, zlogin:6; crates/vr-term/src/terminal.rs:399-404: the VR_IDE_* variables reach every child process
Scenario: zsh exports `VR_IDE_PROFILE_INITIALIZED`, `VR_IDE_LOGIN_INITIALIZED` and `VR_IDE_USER_ZDOTDIR` to every program it starts. If vr-ide is started from a vr-ide zsh tab, it inherits them, and its login zsh tabs skip the user's .zprofile and .zlogin. VS Code removes `VSCODE_*` in `sanitizeProcessEnvironment`.
Fix: in `spawn_with`, `env_remove` the `VR_IDE_INJECTION`, `VR_IDE_SHELL_LOGIN`, `VR_IDE_USER_ZDOTDIR`, `VR_IDE_PROFILE_INITIALIZED` and `VR_IDE_LOGIN_INITIALIZED` variables before the injection adds its own.

Checked and found sound: Feed::feed cached scans (linear, split and partial marks held at most 134 bytes, mark/switch offsets shifted correctly); lock order emulator→marks→nav in snapshot_marked, scroll_to_command, Feed::mark and write; a NUL stamp cannot be forged (vte drops 0x00); stamps are filtered from hyperlinks; the panic path goes through change_term (D-UX4-19 intact); cells_area is used in fit, fit_slot, render_cells, links::underline/grid rect, grid_mouse and the held-drag clamp; the hover goes above the mark on the last row and is cut to the width; zsh scripts are line-for-line VS Code's env/profile/rc/login; non-bash/zsh shells and argument lists start unchanged; SSH and attached terminals get no integration; the user's rc is sourced once and `$?` is restored per PROMPT_COMMAND entry; colours, hover strings, date.ts words, getDurationString, rows/4 and the keys match the VS Code copies.

## Files read
- .worktrees/tc2: crates/vr-term/src/{integration.rs, marks.rs, terminal.rs (diff + feed/change_term/lock), snapshot.rs (diff), types.rs (diff), alt.rs (find_switch)}, crates/vr-term/src/shell/{vr-ide.bash, zsh/*}, crates/vr-ide/src/commands/terminal.rs (diff), crates/vr-ide/src/ui/terminal_view.rs (diff + render_cells/marks/hover), crates/vr-ide/src/links.rs (grid rect), crates/vr-ide/src/{app.rs, place_table.rs, lib.rs, theme.rs, theme/palette.rs, i18n/*.toml} (diff), crates/vr-config/defaults/keymap.toml, crates/vr-config/src/paths.rs (state_dir), README.md, docs/keymap.md, docs/usage.md (diff), the 16 .snap diffs
- $TEAM_WS: 04_dev_TC2.md, decisions.md (D-UX4-11/19/26), 02_tasks-ux4.md (TC2 row); qa-artifacts/TC2/vscode: shellIntegration-bash.sh, shellIntegration-rc.zsh, env/profile/login.zsh, terminalColorRegistry.ts, date.ts, decorationStyles.ts, decorationAddon.ts, terminalActions.ts, markNavigationAddon.ts, terminalConfiguration.ts
- qa-artifacts/TC2-review/src/bash-preexec.sh (official rcaloras/bash-preexec master, plain curl)

## Rule check TC2
| Rule | Status | Evidence |
|---|---|---|
| BASE-9 | pass (minor note) | Reader: a mark that panics goes through change_term (terminal.rs:244) and the tab is reset; garbled or long marks are left to the emulator (marks.rs:87-116); a split mark is held; a failed script write starts the shell plain (integration.rs:145-148 + test). Relative state folder: minor finding 5 |
| BASE-2 | pass | Additive public API: `CommandMark`, `CommandState`, `snapshot_marked`, `scroll_to_command`, `shell_integration`, `SpawnExtras.shell_integration`; `snapshot()` is unchanged (`= snapshot_marked().0`) |
| GOLDEN | pass | 16 snaps: 12 ssh_lost plus render_exited_80x24 add only the ` * ` badge; palette adds 2 rows; the Tip row removed in render_terminal_panel_40x12 / render_exited_40x12 is base drift from the merged f99656fb (welcome tip rule; team/ux4 still holds the stale snap). Each one was read and listed in the notes. The 40-column form change is minor finding 4 |
| REAL | pass | 1-column gutter, ○/●/× with VS Code's #1B81A8 / #F14C4C / lifted #ffffff40, focus colour only on the jump target, banner in the terminal's own colours; no decoration |
| EASE | fail (major via finding 1) | In a venv or conda bash the marks never show the result and ctrl+up goes to the top; 40-column banner verbs lost (finding 4) |
| USER-5 | pass | One key per command: ctrl+up/ctrl+down only in [terminal] (keymap.toml:160-161); the editor's ctrl+up/down are in [editor] (101-102), a different context, the same pattern as ctrl+n/ctrl+w; no [global] binding; not a GNOME/KDE desktop key |
| USER-21 | pass | grep of the task diff: only `/home/u` and `/cfg/zsh` test paths; no names, hosts, accounts or company |
| USER-25 | pass | README one line; usage.md and keymap.md rows are short and plain, with no decision IDs |
| USER-26 | fail (findings 1, 2) | Values copied correctly (colours, hover text, date.ts, getDurationString, keys, rows/4, icons, formatMessageForTerminal) and cited; but VS Code's repeated-A handling and its `bash_preexec_imported` branch were not copied, and neither gap is listed as a D? (TC2) |
| design_taste | pass | Single gutter column, accents only for success, failure and the jump target; graphite chrome unchanged |

CHANGES_REQUESTED

## Re-check R1
Scope: `git show 9338d9a3` (base 499e0935), worktree .worktrees/tc2. Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

### Earlier findings
1. [major] repeated A: **closed**. marks.rs:218-220 (an A while stamping is ignored), 224-229 (an A after a prompt that never ran sets `empty`). This matches VS Code commandDetectionCapability.ts:302-327 (`handlePromptStart` only moves the start of `_currentCommand`) and :436 (a new command only in `handleCommandFinished`). Tests: marks.rs `an_a_inside_a_prompt_is_the_same_prompt`, `a_prompt_drawn_again_leaves_no_mark_on_the_old_one`, and the real-bash venv test.
2. [major] bash-preexec: **closed**. vr-ide.bash:156-160 is VS Code shellIntegration-bash.sh:430-438/489 (hooks in `precmd_functions`/`preexec_functions`, PROMPT_COMMAND and trap untouched). The fixture is byte-identical to the official master copy. But the round adds two new defects, A and B below.
3. [minor] keys without marks: **closed** per D-UX4-28. commands/terminal.rs:2270-2274 and 2282-2284; handle_key 2436 filters only the two mark commands, so other `[terminal]` keys and the editor's `[editor]` ctrl+up/down are unchanged. An editor-strip terminal sends the key to its program, as it does every key.
4. [minor] 40-col verbs: **closed** per D-UX4-29. terminal_view.rs:504-517, en/vi `exit_tight`. The snapshot has one changed row: ` *  exited 3 · Enter restart · ctrl+w   ` (40 cells, fits).
5. [minor] relative folder: **closed**. integration.rs:61 (`std::path::absolute`, `None` → plain shell), 138-145 `private_dir` (also used for the zsh parent, :89). A symlinked folder: `set_permissions` follows it. A target that another user owns fails with EPERM, so `inject` returns None and the shell starts plain. A target that the user owns becomes 0700. Both are acceptable.
6. [minor] env leak: **closed**. integration.rs:31-39; terminal.rs:402-405 removes them before `opts.env` (409-411) and the injection's env, so the caller's explicit values win. VR_IDE_CONFIG_DIR/STATE_DIR are kept (D? accepted).

### New findings
[major] crates/vr-term/src/shell/vr-ide.bash:61-64 (with 141-148): moving the subshell check made an empty Enter after shared-history reads a Success command
Scenario: the common shared-history rc `PROMPT_COMMAND='history -a; history -n'`, with two tabs open. Tab 2 runs any command. In tab 1 the user presses Enter on an empty line. `__vr_ide_prompt_cmd_original` evals `history -n` first, which reads tab 2's line, so HISTCMD grows. Then `__vr_ide_command_complete` takes the growth for a subshell line and sends `C`, `D;0`. Result: a ● success mark and a ctrl+up stop on an empty line. Proven (bash 5.3.9, -i, probe in qa-artifacts/TC2-review/probe/): the new script gives `133;C 133;D;0` for that empty line, and the base 499e0935 script gives a bare `133;D`. It is a regression, because the old check ran in the DEBUG trap before the user's PROMPT_COMMAND. The bash-preexec branch has the same problem: user precmd hooks run before `__vr_ide_prompt_cmd`.
Fix: record HISTCMD before any user hook runs. Do it on the first line of `__vr_ide_prompt_cmd_original` and `__vr_ide_prompt_cmd` (before the eval loop) and compare that value. In the bash-preexec branch, put a small snapshot function first: `precmd_functions=(__vr_ide_hist_snap "${precmd_functions[@]}")`. Add a real-bash test: `history -a; history -n`, append a line to HISTFILE from outside, then Enter → no mark.

[major] crates/vr-term/src/shell/vr-ide.bash:109 (and 121, 160): the PROMPT_COMMAND prefix rule drops real user commands
Scenario: the `"$BASH_COMMAND "*` / `"$BASH_COMMAND;"*` match treats any user command that is a word-prefix of a PROMPT_COMMAND line as a prompt command. Proven with an entry added after start-up, `PROMPT_COMMAND=("history -a" ...)`, plus HISTCONTROL=ignoredups. The first `history | wc -l` gets its C only at the next prompt, after its output. The same command repeated gets a bare `D`, so it has no mark. The same rule runs in the bash-preexec branch. On bash 5.0-5.2 (DEBUG form, not runnable here, read from the source) BASH_COMMAND is the user's command and PROMPT_COMMAND still holds the user's own entries (for example `history -a`), so `history` or `echo` typed alone are dropped there too. The rule is neither VS Code's (only `__vsc_prompt*`) nor bash-preexec's (`__bp_in_prompt_command`: split on `;` and newline, trim, exact match) (USER-26).
Fix: copy bash-preexec's exact rule. In the bash-preexec branch, skip the check (bash-preexec already filters before it calls preexec hooks).

## Files read
- .worktrees/tc2: diff of 9338d9a3; crates/vr-term/src/shell/vr-ide.bash (whole), marks.rs:150-300, terminal.rs:370-430, commands/terminal.rs:158-240 and 2400-2460, zsh/* (ZDOTDIR lines), tests/shell_integration.rs:340-470
- $TEAM_WS: review_TC2.md, 04_dev_TC2.md `## Fix round 1`, decisions.md (D-UX4-28/29); qa-artifacts/TC2/vscode/{shellIntegration-bash.sh:360-500, commandDetectionCapability.ts:300-440}; qa-artifacts/TC2-review/src/bash-preexec.sh (`__bp_in_prompt_command`, the install and PS0 parts)

## Rule check TC2 (R1)
| Rule | Status | Evidence |
|---|---|---|
| earlier findings 1-6 | pass | All closed (above) |
| BASE-9 | pass | absolute() failing → None (integration.rs:61); private_dir failing → None → plain shell; a set_permissions EPERM on a foreign symlink target → plain shell |
| GOLDEN | pass | One snap (render_exited_terminal_40x12), one row changed, compared with the old row |
| USER-26 | fail | handlePromptStart and the bash_preexec_imported branch are copied and cited; the PROMPT_COMMAND prefix rule is invented (new finding 2) |
| USER-21 | pass | The diff holds only `/home/u` and tempdir paths; no names, hosts or accounts |
| USER-25 | pass | usage.md and keymap.md lines are short and plain; no decision IDs (D-UX4-28 only in code comments) |
| Licence (bash-preexec) | pass | tests/fixtures only, MIT LICENSE.md with copyright line, byte-identical to official master, referenced only by tests/shell_integration.rs |

CHANGES_REQUESTED

## Re-check R2
Scope: `git show 5162fbb4` (base 9338d9a3), worktree .worktrees/tc2: vr-ide.bash and tests/shell_integration.rs only. Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

### R1 new findings
1. [major] empty Enter after a history read: **closed**. vr-ide.bash:58-67, 76, 100-103: the subshell check compares `\#` read with `${__vr_ide_count_prompt@P}`. `\#` is bash's `current_command_number`, which only `reader_loop` raises, and only when a line parsed to a command. PROMPT_COMMAND, precmd hooks, `history -n/-r`, `source` and `eval` all go through `parse_and_execute`, so they do not raise it. Real bash 5.3.9 probe (qa-artifacts/TC2-review/probe/r2/, non-tty `-i` and a `script` pty):
   - Plain branch with `PROMPT_COMMAND='history -a; history -n'`: an empty line, a comment, a whitespace-only line, and an empty line after another writer's lines were read in all give a bare `D`. `(exit 3)` gives `C D;3`. ` (exit 4)` with ignorespace gives `C D;4`. `(exit 3)` repeated with ignoredups gives `C D;3`. A three-line `if … (exit 5) … fi` gives `C D;5`. `echo a; (exit 7)` gives `C D;7`.
   - `set -o vi` in a pty: an empty line, ESC+Enter and `#c` give `D`. The `ESC k` recall gives `C D;0`. An empty line after a history read gives `D`.
   - The default PS1 (no `\#`) has no effect, because the count uses its own variable.
   - bash-preexec: the PS0 form (5.3) and the DEBUG form (5.0-5.2, forced by a copy with line 465 = `if false`, run in a pty) were both run with `history -a; history -n` in PROMPT_COMMAND and in a precmd hook. In both, the empty lines after a history read give `D`. `echo first` gives `C` before its output, and `(exit 3)` gives `C D;3`.
   - Bash < 4.4: the `@P` body is parsed but never run. bash parses a parameter operator only when it expands it; a probe with an unknown operator in an unexecuted function body parses fine. The count stays 0, so no wrong `C` is sent. A subshell-only line gets a bare `D`, as in VS Code, which has no subshell check (the notes say so).
2. [major] PROMPT_COMMAND prefix rule: **closed**. vr-ide.bash:111-131 are `__bp_trim_whitespace` (bash-preexec.sh:118-123) and `__bp_in_prompt_command` (:296-313) line for line. The only changes are the names and `builtin`. vr-ide.bash:139-144 keeps VS Code's own `__vsc_prompt*` test (shellIntegration-bash.sh:415). In the bash-preexec branch (`__vr_ide_bash_preexec=1`, :181), vr-ide leaves the filtering to bash-preexec, which filters at bash-preexec.sh:363 before it calls the hooks at :377. Probe: `history | wc -l` twice gives `C` before the output both times. `cat /dev/null` and `history -a` typed alone get a late `C` from the count, still `D;0`, which is bash-preexec's own limit.

### Earlier findings 1-6
None regressed. This round changes no file of findings 1 and 3-6. The bash-preexec branch from finding 2 is unchanged at vr-ide.bash:178-183. The notes report shell_integration 13/13 (3 runs) and vr-ide terminal 256 passed.

### New findings
[minor] crates/vr-term/src/shell/vr-ide.bash:108: the copied bash-preexec code carries no copyright line
Scenario: about 20 lines are copied verbatim into a script that ships in the binary and is written to each user's state folder. MIT requires the copyright and permission notice in "copies or substantial portions". The comment gives only `(rcaloras/bash-preexec, MIT)`. The fixture's LICENSE.md is test-only and does not ship. vr-ide is MIT itself, and VS Code credits its starship borrowing with one line (shellIntegration-bash.sh:429), so the risk is low.
Fix: add one comment line `Copyright (c) 2017 Ryan Caloras and contributors, MIT License (https://github.com/rcaloras/bash-preexec)`, or add a third-party notice that ships.

## Files read
- .worktrees/tc2: `git show 5162fbb4` (both files), crates/vr-term/src/shell/vr-ide.bash (whole), tests/shell_integration.rs (diff, start/T helpers), tests/fixtures/bash-preexec/LICENSE.md (head), LICENSE (head), Cargo.toml (licence), zsh/* (heads)
- $TEAM_WS: review_TC2.md, 04_dev_TC2.md `## Fix round 2`; qa-artifacts/TC2-review/src/bash-preexec.sh (110-130, 290-400, 460-470); qa-artifacts/TC2/vscode/shellIntegration-bash.sh (410-460)

## Rule check TC2 (R2)
| Rule | Status | Evidence |
|---|---|---|
| R1 new findings A, B | pass | Both closed; real-bash probes in qa-artifacts/TC2-review/probe/r2/ (above) |
| earlier findings 1-6 | pass | Files untouched; finding 2's branch intact; the notes' test logs are green |
| BASE-9 | pass | bash < 4.4 falls back to count 0 (no wrong mark, no error). `read -rd ''` returns 1 only inside an `if` condition, so errexit cannot end the shell. A bash-preexec loaded later by hand keeps vr-ide's own filter. Nothing here can stop the shell from starting plain |
| GOLDEN | n-a | No snapshot changed this round |
| USER-26 | pass | `__bp_trim_whitespace` / `__bp_in_prompt_command` are exact copies; VS Code's `__vsc_prompt*` test and its bash-preexec branch are kept and cited. The `\#` count is vr-ide's own D? (TC2) round 2 and is not called VS Code's behaviour |
| USER-21 | pass | The diff holds only tempdir/`$HOME` paths and the public upstream `rcaloras/bash-preexec`; no names, hosts or accounts |
| Licence (bash-preexec) | pass (minor) | Origin and licence named; copyright line missing (minor finding) |

APPROVED
