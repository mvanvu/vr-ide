# BUG-TCOPY

Root cause: terminal.rs / ai/mod.rs handle_key had no ctrl+shift+c built-in (only mouse-up copied), so the key fell to term_key and was sent to the program as ctrl+c. vr-window delivers CONTROL|SHIFT with 'C' (input/key.rs), same as ctrl+shift+v; legacy terminals cannot tell the two apart (out of reach).

Change (worktree .worktrees/term-copy): commands/terminal.rs (copy_chord, copy_chord_selection, handled before the selection reset and before the exited check, after the user keymap lookup so a [terminal] entry wins), ai/mod.rs (same), i18n en/vi `terminal.nothing_to_copy`, keymap.toml comments, README.md, docs/keymap.md, tests in terminal_tests.rs.
No selection: notice "nothing selected to copy", nothing sent. ctrl+c unchanged.

Output: `cargo test -p vr-ide --lib ctrl_shift_c` -> 3 passed; `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> rc=0 (via run-heavy).

## Red proof (BASE-3)
Copy branches disabled (`false && ...`) in terminal.rs and ai/mod.rs, then `cargo test -p vr-ide --lib ctrl_shift_c`:
```
test terminal_tests::ctrl_shift_c_copies_an_ai_session_selection ... FAILED
test terminal_tests::ctrl_shift_c_without_a_selection_says_so_and_copies_nothing ... FAILED
test terminal_tests::ctrl_shift_c_copies_the_selection_and_never_reaches_the_program ... FAILED
test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 3239 filtered out
```
Originals restored and `cmp` identical. Green with the real code:
```
test terminal_tests::ctrl_shift_c_copies_an_ai_session_selection ... ok
test terminal_tests::ctrl_shift_c_without_a_selection_says_so_and_copies_nothing ... ok
test terminal_tests::ctrl_shift_c_copies_the_selection_and_never_reaches_the_program ... ok
test result: ok. 3 passed; 0 failed; 3239 filtered out
```
Guard: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` -> rc=0.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | scope: only copy chord, docs, i18n, tests |
| BASE-3 | pass | red then green, see Red proof |
| BASE-4 | pass | trimmed real output above |
| BASE-5 | pass | every cargo run via run-heavy.sh |
| COST-37 | pass | same |
| BASE-11 | pass | no checkout/restore/stash/reset; mutation undone with cp + cmp |
| BASE-20 | pass | keymap.toml comment, README, docs/keymap.md, doc comments updated |
| BASE-23 | pass | terminal panel, SSH tab, full-screen terminal share handle_key; AI sessions in ai/mod.rs; vr-window delivers CONTROL|SHIFT 'C' (key.rs); --tui legacy: indistinguishable from ctrl+c, host owns it |
| BASE-25 | pass | fmt --check + clippy -D warnings rc=0 |
| BASE-37 | pass | not replayed on a real build: no key-injection tool, session runs inside the user's vr-ide; tests drive App::handle_key |
| BASE-51 | pass | originals copied to qa-artifacts/BUG-TCOPY, restored, cmp identical |
| COST-1 | pass | related tests only |

n-a: BASE-2, BASE-6, BASE-7, BASE-8, BASE-9, BASE-10, BASE-12, BASE-13, BASE-14, BASE-15, BASE-16, BASE-17, BASE-18, BASE-19, BASE-21, BASE-22, BASE-24, BASE-26, BASE-27, BASE-28, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-35, BASE-36, BASE-38, BASE-39, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-46, BASE-47, BASE-48, BASE-49, BASE-50, BASE-52, BASE-53, BASE-54, BASE-55, COST-2, COST-3, COST-4, COST-5, COST-6, COST-7, COST-8, COST-9, COST-10, COST-11, COST-12, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-31, COST-32, COST-33, COST-34, COST-35, COST-36, COST-38, COST-39 (not exercised by this bug fix)

DONE
