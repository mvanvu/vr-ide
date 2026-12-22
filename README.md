# vr-ide

A fast, non-modal IDE written in Rust. One key per command, small memory use.

It opens its own window, or runs in the terminal over SSH.

## Features

- **Editor:** tabs, fuzzy Go to File, undo/redo, and find and replace for a file or the project.
- **Syntax highlighting:** 19 languages built in.
- **Explorer:** create, rename, copy, move, and delete to the trash; compact folders, indent guides, follows the active file, Collapse All (`ctrl+left`).
- **Pictures and video:** images open in a tab; a video shows its first frame and opens in your own player.
- **Workspaces:** several folders in one window, with session restore.
- **Terminal panel:** several tabs, with clickable links (``ctrl+` ``).
- **Terminal commands:** a mark per command shows success or failure; `ctrl+up` / `ctrl+down` jump between them.
- **SSH:** open, edit and search folders on a remote server.
- **Git:** changed-line marks, branch, and blame.
- **Safe saves:** never overwrites changes made elsewhere, and recovers unsaved text after a crash.
- **Window:** X11 and Wayland, Vietnamese input, custom font.
- **Not yet:** LSP.

## Requirements

- Linux, with X11 or Wayland for the window (any terminal for `--tui`).
- To build from source: Rust and git.
- Optional: `ffmpeg`, for video cover pictures.

## Install

Latest release (Ubuntu 24.04+, amd64), run as your own user:

```sh
wget -qO- https://github.com/mvanvu/vr-ide/releases/latest/download/vr-ide-install.sh | sh
```

Update:

```sh
vr-ide-update
```

Remove:

```sh
sudo apt remove vr-ide
```

From source:

```sh
git clone https://github.com/mvanvu/vr-ide.git
cd vr-ide
scripts/install.sh
```

More install options: [docs/install.md](docs/install.md).

## Quick start

```sh
vr-ide              # open the current directory
vr-ide <dir>        # open a folder
vr-ide <file>       # open a file
vr-ide --session    # reopen the last session
vr-ide --tui        # run in the terminal
```

- `F1` opens the command palette. `ctrl+q` quits.
- `ctrl+e` shows the explorer, `ctrl+p` finds a file, `ctrl+f` searches.

To change a key, add it to `~/.config/vr-ide/keymap.toml`:

```toml
# ~/.config/vr-ide/keymap.toml
"f2" = "file.reload"                     # add a key
"ctrl+q" = ""                            # remove a built-in key
```

## Documentation

- [Using vr-ide](docs/usage.md)
- [Install](docs/install.md)
- [Configuration](docs/configuration.md)
- [Keymap](docs/keymap.md)
- [Slash commands](docs/commands.md)
- [Languages](docs/languages.md)
- [SSH connections](docs/remote.md)
- [Troubleshooting, recovery and safety](docs/troubleshooting.md)
- [Roadmap and benchmark](docs/roadmap.md)

## License

[MIT](LICENSE), Copyright (c) 2026 Mai Vu. The vendored Blade, Twig and Vue grammars are MIT too (see `packaging/deb/copyright`).

The window's file-type icons come from a 24-glyph subset of Symbols Nerd Font Mono (MIT, Ryan L
McIntyre and the Nerd Fonts contributors) embedded in the binary: `assets/fonts/VrIdeIcons.ttf`,
licence in `assets/fonts/VrIdeIcons-LICENSE.txt`.

The window's default font is JetBrains Mono (SIL Open Font License 1.1, The JetBrains Mono Project Authors), embedded in the binary: `assets/fonts/JetBrainsMono-*.ttf`, licence in `assets/fonts/JetBrainsMono-LICENSE.txt`.
