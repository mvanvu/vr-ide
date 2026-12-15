# Troubleshooting, recovery and safety

## Troubleshooting

- **A key does nothing.** In `--tui`, `ctrl+shift+f`, `ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i` may not arrive. Use the palette (`F1`). Your window manager or terminal may also take a key; rebind it in `keymap.toml`.
- **Typing does nothing ("Read mode: ctrl+i to edit").** Press `ctrl+i` (in a plain terminal: `F1`, then Enter Edit Mode).
- **Backspace shows or hides hidden files.** Your terminal sends Backspace as `ctrl+h`. Make it send DEL (0x7f), or rebind `explorer.toggle_hidden`.
- **`ctrl+[` does not outdent.** Terminals send it as `Esc`. Use `shift+tab`.
- **Copy does not reach the clipboard over SSH.** Allow OSC 52 in your local terminal (tmux: `set -g set-clipboard on`).
- **Leftover `.vr-ide-save-*.tmp`, `.vr-ide-conflict-*` or `.*.vr-tmp-*` files** after a failed save or move. They may hold your only copy, so vr-ide never deletes them. Check, then remove them yourself.
- **Lost unsaved text after a crash.** See Recovery below.
- **`vr-ide: path does not exist`.** Give one existing file or folder.
- **`cargo: command not found`.** Add `~/.cargo/bin` to your `PATH` ([install](install.md#requirements)).

## Recovery

After a crash, every unsaved buffer is saved to `~/.local/state/vr-ide/recovery/<timestamp>-<path>`. Choosing Discard when you close a tab or quit also keeps a copy there. Recovery files are never written into your project.

## Safety model

- Saves are atomic: the new text is written next to the file, then renamed over it.
- vr-ide never overwrites a version someone else wrote. If the file changed on disk, the save stops and asks.
- If another program writes during a save, vr-ide restores that version or keeps it as `.vr-ide-conflict-*`.
- Deleting in the explorer asks first and moves the item to the system trash.
- Explorer copy, move and rename never overwrite.
- Terminal links open only `http`, `https` and files in your workspace.

## Terminal notes

These apply only in `--tui`. The window has no such limits.

- A terminal with the kitty keyboard protocol (kitty, WezTerm, foot, Ghostty, recent Alacritty) sends every key. It is not required.
- Without it, four keys cannot be sent: `ctrl+shift+f`, `ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i`. A start-up notice lists them. `F1` opens the palette, which runs every command.
