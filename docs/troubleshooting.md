# Troubleshooting, recovery and safety

## Troubleshooting

- **A key does nothing.** In `--tui` without the kitty keyboard protocol, `ctrl+shift+f`,
  `ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i` cannot be sent. Use the palette (`F1`). Your window
  manager or terminal may also take a key; rebind it in `keymap.toml`.
- **Typing does nothing ("Read mode: ctrl+i to edit").** The tab is in read mode. Press `ctrl+i`
  to edit (in a plain terminal: `F1`, then Enter Edit Mode).
- **Backspace shows or hides hidden files.** Your terminal sends Backspace as `ctrl+h`. Set it to
  send DEL (0x7f), or rebind `explorer.toggle_hidden`.
- **`ctrl+[` does not outdent.** Terminals send it as `Esc`. Use `shift+tab`.
- **Copy does not reach the clipboard over SSH.** Your local terminal must allow OSC 52 (tmux:
  `set -g set-clipboard on`).
- **Leftover files** named `.vr-ide-save-*.tmp`, `.vr-ide-conflict-*` or `.*.vr-tmp-*` after a failed
  save or move. vr-ide never deletes them because they may hold your only copy. Check and remove them yourself.
- **Lost unsaved text after a crash.** See Recovery below.
- **`vr-ide: path does not exist`.** Give one existing file or folder.
- **`cargo: command not found`.** Add `~/.cargo/bin` to your `PATH` ([install](install.md#requirements)).

## Recovery

If vr-ide crashes, it saves every unsaved buffer to
`~/.local/state/vr-ide/recovery/<timestamp>-<path>`. Choosing Discard when you close a tab or quit
also keeps a copy there. Recovery files are never written into your project.

## Safety model

- Saves are atomic: the new text is written next to the file, then renamed over it.
- vr-ide never overwrites a version someone else wrote. If the file changed on disk, the save stops
  and asks.
- If another program writes the file during a save, vr-ide puts that version back or keeps it as
  `.vr-ide-conflict-*` next to the file.
- Deleting in the explorer asks first and moves the item to the system trash.
- Explorer copy, move and rename never overwrite an existing item.
- Terminal links open only `http`, `https` and files in your workspace, and always the address shown.

## Terminal notes

These apply when vr-ide runs in a terminal (`--tui`). The window has no such limits.

- The kitty keyboard protocol (kitty, WezTerm, foot, Ghostty, recent Alacritty) is not required.
- Four default keys need it: `ctrl+shift+f`, `ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i`. A start-up
  notice lists them. `F1` opens the palette, which runs every command.
