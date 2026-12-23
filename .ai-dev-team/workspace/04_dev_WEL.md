# WEL a hidden welcome screen hides its whole panel

Worktree .worktrees/wel (team/wel, base c039c268). Side fe.

- Hidden editor part = no document, no editor-area terminal, find box closed, welcome not visible (`App::nothing_for_editor`; `ui::welcome::visible` unchanged).
- `layout::hide_editor`: the panel takes its whole column from row 0; with no panel the left column takes the screen width (no gap column, one card). `AppLayout::editor_hidden` marks the frame.
- Focus on the editor moves to the panel, else the left column; it returns through `unseen_focus` when content arrives.
- While hidden: no edge to drag, `terminal.grow`/`shrink` do nothing, stored sizes untouched.
- D? (WEL): grow/shrink are silent no-ops while the panel fills the column (changing a stored size with nothing to see it on was the other reading).

## Files
crates/vr-ide/src/app.rs
crates/vr-ide/src/app_tests.rs
crates/vr-ide/src/changes_tests.rs
crates/vr-ide/src/commands/explorer.rs
crates/vr-ide/src/commands/terminal.rs
crates/vr-ide/src/divider_tests.rs
crates/vr-ide/src/explorer_git_tests.rs
crates/vr-ide/src/explorer_icon_tests.rs
crates/vr-ide/src/explorer_menu_tests.rs
crates/vr-ide/src/explorer_tests.rs
crates/vr-ide/src/explorer_tree_tests.rs
crates/vr-ide/src/popup_cards_tests.rs
crates/vr-ide/src/terminal_right_tests.rs
crates/vr-ide/src/ui/layout.rs
crates/vr-ide/src/ui/mod.rs
crates/vr-ide/src/welcome_rule_tests.rs
crates/vr-ide/src/workspaces_section_tests.rs
docs/usage.md

## Tests added (welcome_rule_tests.rs)
a_right_terminal_takes_the_whole_column_of_a_hidden_editor, a_bottom_terminal_takes_the_whole_column_of_a_hidden_editor, the_left_column_alone_fills_the_width, a_file_or_a_shown_welcome_brings_the_editor_back_with_the_users_sizes, closing_the_last_tab_moves_the_focus_off_the_hidden_editor, commands_that_focus_the_editor_do_not_strand_the_focus, a_file_opened_from_a_focused_terminal_gets_the_keys, a_hidden_editor_has_no_edge_to_drag_and_no_size_to_step, showing_the_terminal_over_a_full_width_explorer_keeps_the_explorer, every_screen_size_draws_a_hidden_editor

Changed tests: the two blank-area asserts in welcome_rule_tests now assert the new rule. View tests that relied on the blank editor keep an editor-area tab (`app_tests::keep_editor_shown`) so their narrow-column intent holds; the divider close-mark loop stops when the tab strip is gone.

Snapshots changed: none.

## Red proof
qa-artifacts/WEL/red.log (field added, behavior not): 8 failed, 7 passed.

## Commands
- `cargo check --workspace --all-targets`: exit 0 (check.log)
- `cargo test -p vr-ide --lib` (whole lib, since focus handling changed): 2342 passed, 0 failed, 11 ignored (lib.log)
- after comment-only edits: `-- welcome_rule card popup`: 36 passed (final.log)
- `cargo clippy -p vr-ide --all-targets -- -D warnings`: exit 0 (clippy.log)
- `rustfmt --edition 2024 --check` on changed files: clean
- A `git checkout` line in one command was refused by the guard (BASE-24); the file damage from a bad substitution was repaired by editing.

## Render 120x40, before
```
== right terminal
▾ .tmpe9Q7NN                   ws                                       >_ sh x  +             ctrl+` hide |
│ ● a.txt                                                                           $ ls --color                        |
                                                                                    docs  src  README.md  run.sh        |
                                                                                    $ echo 'xin chào 世 界 '              |
                                                                                                                        |
 ws                                                                                                        |
== bottom terminal
▾ .tmpYiRAbp                   ws                                                                          |
│ ● a.txt                                                                                                               |
                                                                                                                        |
                                                                                                                        |
                                                                                                                        |
 ws                                                                                                        |
== explorer alone
▾ .tmpTMjtKh                   ws                                                                          |
│ ● a.txt                                                                                                               |
                                                                                                                        |
                                                                                                                        |
                                                                                                                        |
 ws                                                                                                        |
== search open
▾ .tmpSo2IoW                   ws                                       >_ sh x  +             ctrl+` hide |
│ ● a.txt                      Project                                              $ ls --color                        |
                              /re/ regex · …/i ignore case · \/ a slash             docs  src  README.md  run.sh        |
                                                                                    $ echo 'xin chào 世 界 '              |
                                                                                                                        |
 ws                                                                                                        |
```
## Render 120x40, after
```
== right terminal
▾ .tmpqow1qW                   >_ sh x  +                                                                   ctrl+` hide |
│ ● a.txt                     $ ls --color                                                                              |
                              docs  src  README.md  run.sh                                                              |
                              $ echo 'xin chào 世 界 '                                                                    |
                                                                                                                        |
 TERM  sh                                                                                      1/1 · 80×9 · ctrl+` hide |
== bottom terminal
▾ .tmp1kvLlV                   >_ sh x  +                                                                   ctrl+` hide |
│ ● a.txt                     $ ls --color                                                                              |
                              docs  src  README.md  run.sh                                                              |
                              $ echo 'xin chào 世 界 '                                                                    |
                                                                                                                        |
 TERM  sh                                                                                      1/1 · 80×9 · ctrl+` hide |
== explorer alone
▾ .tmpuQD21Z                                                                                                            |
│ ● a.txt                                                                                                               |
                                                                                                                        |
                                                                                                                        |
                                                                                                                        |
 ws                                                                                                        |
== search open
▾ .tmpxkWqrw                   ws                                       >_ sh x  +             ctrl+` hide |
│ ● a.txt                      Project                                              $ ls --color                        |
                              /re/ regex · …/i ignore case · \/ a slash             docs  src  README.md  run.sh        |
                                                                                    $ echo 'xin chào 世 界 '              |
                                                                                                                        |
 ws                                                                                                        |
```

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| move focus off an undrawn part | app.rs | reused `stand_in` / `unseen_focus` |
| panel rect, cards | ui/layout.rs | extended `compute` output and `cards` |
| test helpers | app_tests, terminal_tests | reused `test_app`, `draw`, `fake_tab`, `run` |

## Failure cases
- zero-size editor area breaks something drawn or hit-tested: test welcome_rule_tests::every_screen_size_draws_a_hidden_editor
- focus stuck on a part with no cells: tests closing_the_last_tab_..., commands_that_focus_the_editor_...
- stored split sizes changed by the filled state: test a_hidden_editor_has_no_edge_to_drag_and_no_size_to_step
- key arriving before the next frame after the panel is shown: test showing_the_terminal_over_a_full_width_explorer_keeps_the_explorer

## Self-review
Full-screen terminal frames keep `editor_hidden` false. Screens under 3 rows are not changed. The terminal resize goes through `fit`, a no-op while the grid is equal.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to layout, focus and their tests, plus one docs line; quick pass 1 touched app.rs and welcome_rule_tests.rs only |
| BASE-2 | pass | `ui::welcome::visible` and the session file code are not in the diff |
| BASE-3 | pass | qa-artifacts/WEL/red.log (8 failed before the code); qa-artifacts/WEL-q1/red.log (3 failed before the fix) |
| BASE-4 | pass | qa-artifacts/WEL-q1/check.log, tests.log, tests-older.log, clippy.log |
| BASE-9 | pass | no input, file or process handling added; layout only |
| AC-6 | pass | welcome_rule_tests (WEL-q1/tests.log); renders above |
| AC-7 | pass | a_right_terminal_takes_the_whole_column_...: panel tab bar on row 0; terminal_right_tests pass |
| USER-3 "no UI spec, no mockup" | pass | none written; layout taken from the brief |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | layout and focus decided in code, ui/mod.rs |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | added text in diff and these notes names none; renders use `demo` / `ws` |
| USER-22 "remove everything means everything" | n-a | nothing user-facing removed; `grep -rn editor_is_blank crates`: 0 hits |
| USER-25 "user docs use plain everyday language, short sentences, one line per feature" | pass | docs/usage.md "Welcome screen" |


## Quick pass 1
- Finding 1: a key or paste delivered to the part standing in for a hidden editor part drops the `unseen_focus` pair (`App::settle_in_stand_in`, app.rs), so that part keeps the keys. Input for a dialog, menu or palette does not count. With nothing delivered, the focus still returns to the editor part.
- Limited to the hidden editor part (`layout.editor_hidden`): the older tests of small windows (changes_tests, find_tests, terminal_full_tests) expect the pair to stay after a key and are unchanged.
- Finding 2: `every_screen_size_draws_a_hidden_editor` opens the palette with `commands::palette::open` and asserts it has the focus and, from 40x12, is drawn over a hidden editor part.
- Tests added: a_key_or_a_paste_delivered_to_the_stand_in_keeps_it_there, an_unused_stand_in_gives_the_keys_back_to_the_editor_part, a_key_for_a_dialog_does_not_settle_the_stand_in.
- Red proof (qa-artifacts/WEL-q1/red.log, before the fix): 14 passed, 3 failed: the delivered-key test (focus Editor, want Terminal); the palette step with the old `palette.open` (focus Explorer, want Palette); a first draft of the modal test that used the palette, since replaced by the dialog test.
- `cargo check --workspace --all-targets`: exit 0.
- `cargo test -p vr-ide --lib -- welcome_rule focus app_tests terminal_right layout explorer`: 343 passed, 0 failed.
- `cargo test -p vr-ide --lib -- changes_tests terminal_full find_tests`: 131 passed, 0 failed, 4 ignored.
- `cargo clippy -p vr-ide --all-targets -- -D warnings`: exit 0. rustfmt check on the two files: clean. Build target removed, logs kept.
- Nothing left running.

DONE WEL
