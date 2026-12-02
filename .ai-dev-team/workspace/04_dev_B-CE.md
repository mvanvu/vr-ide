# B-CE: Ctrl+End does not reach Claude Code in a vr-ide terminal / AI tab

Status: BLOCKED (root cause not found inside vr-ide; no fix made).

## Repro (tests added, unstaged)
- `crates/vr-ide/src/terminal_tests.rs`: `end_and_home_with_modifiers_reach_the_program_unchanged` (terminal tab, `stty -echo; cat -v`).
- `crates/vr-ide/src/ai_tests.rs`: `end_and_home_with_modifiers_reach_a_focused_ai_session` (AI tab, fake claude = `cat -v`, tty echo off).
- Both check ctrl+end `^[[1;5F`, ctrl+home `^[[1;5H`, shift+end `^[[1;2F`, end `^[[F`, with `keyboard_enhanced` true and false.
- Result: both GREEN on unmodified code (`1 passed` each). They could not be shown red, so they are regression guards.

## Trace (all checked, none loses the key)
- `crates/vr-ide/src/app.rs` route_key: only Release and SUPER/HYPER keys are dropped.
- Terminal tab: `commands/terminal.rs` handle_key looks up only the `[terminal]` keymap. No default binds ctrl+end (only `commands/edit.rs:288` for the editor).
- AI tab: `ai/mod.rs` handle_key. board_tab, agent_tab and review handlers only take keys when the board, agent pane or review list is shown or focused (review list swallows modified keys only while explicitly focused, `ai/review.rs:340`).
- `term_key` and `vr_term::encode_key`: modifier kept; DECCKM only affects unmodified keys (xterm behaviour).
- Window frontend `vr-window/src/input/key.rs`: named keys keep all modifiers. `--tui`: crossterm decodes CSI 1;5F as ctrl+end.
- Scrollback: the key calls scroll_to_bottom after encoding but still sends the bytes.
- vr-term does not answer kitty keyboard queries (alacritty_terminal `kitty_keyboard` off), TERM=xterm-256color, so a program stays on legacy encoding.

## Open
The bytes Claude Code receives are exactly `ESC [ 1 ; 5 F`. If it still does not jump, the cause is on Claude Code's side or in the real outer terminal/window event. Needs from the user: confirm window or `--tui`, and whether Claude's own keybinding for ctrl+end is customised. A real-claude check was out of bounds.

## Not run
Gate (remote_guard, `-p vr-ide --lib`, clippy) not run: no code change to gate. `cargo fmt --check` was fixed by hand for the new test.

## Rule compliance
| ID | Result |
|---|---|
| USER-13 "vr-ide code is the primary decision maker: every decision code can make deterministically is made by vr-ide code, not the model or the user" | n-a, no change made |
| D125 | pass, accounts, ~/.claude and ~/.ssh not read |
