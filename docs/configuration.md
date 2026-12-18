# Configuration

| File | What it holds |
|---|---|
| `~/.config/vr-ide/settings.toml` | Tab width, explorer, terminal, language, window font. Defaults: `crates/vr-config/defaults/settings.toml` |
| `~/.config/vr-ide/keymap.toml` | Key overrides. See [keymap.md](keymap.md) |
| `~/.config/vr-ide/languages.toml` | File patterns to language. See [languages.md](languages.md) |

All files are optional. A bad entry shows a notice; the rest still applies. Saving a file applies it at once. `/config` and `/keymap` open them.

Common settings:

- `language`: `"en"` or `"vi"` (`/lang en`, `/lang vi`).
- `explorer_compact_folders`: show a chain of single folders as one row, like `src/main/java` (on).
- `explorer_auto_reveal`: open and select the active file in the explorer when you switch files (on).
- `explorer_icons`: the icon before a file name: `"auto"` (a symbol per file type in the window, a coloured dot with `--tui`), `"glyphs"` (symbols everywhere; the terminal font needs Nerd Font symbols) or `"dots"`.
- `scrollback`, `terminal_height_percent`, `terminal_position`, `terminal_width_percent`: the terminal panel.
- `terminal_pass_nul`: send `ctrl+space` to terminal programs (off).
- `[agent]` `command`: what `ctrl+shift+a` runs in the terminal, with arguments if you like (`claude`).
- `git_inline_blame`: blame on the cursor line (off).
- `prefer_newest_install`: run the most recently installed vr-ide (on).
- `max_highlight_bytes`: largest file that gets colours (10 MiB).

```toml
# ~/.config/vr-ide/settings.toml
tab_width = 2
insert_spaces = false
show_ignored = false
```

```toml
# ~/.config/vr-ide/keymap.toml
"f2" = "file.reload"                     # add a key (one key per binding)
"ctrl+q" = ""                            # remove a built-in binding
```

## Window font

Used by the window only.

| Setting | Default | Meaning |
|---|---|---|
| `font_family` | `""` | Font family name. Empty is the built-in JetBrains Mono. A name you set is used instead; letters it lacks come from other installed fonts |
| `font_size` | `11.0` | Points, 6 to 72 |
| `line_height` | `1.2` | Multiple of the font size, 1.0 to 2.0 |

```toml
# ~/.config/vr-ide/settings.toml
font_family = "Fira Code"
font_size = 12.0
line_height = 1.3
```

A font that is not installed gives a warning and the built-in font is used. An out-of-range value is reported and the default stays.

## Syntax highlighting

Files are coloured by language. Supported: PHP, Blade, Twig, JavaScript (and JSX), TypeScript, TSX, Vue, HTML, CSS, SCSS, Dart, Go, Python, Rust, JSON, YAML, TOML, Markdown and XML. Other files open as plain text. Full list: [languages.md](languages.md).

`languages.toml` maps file names to languages:

```toml
# ~/.config/vr-ide/languages.toml
[javascript]
extensions = ["js", "mjs", "cjs", "jsx", "es6"]   # also colour .es6 files

[php]
files = ["*.ctp"]                                  # CakePHP templates
```

Each table can set `extensions` (no dot), `files` (names or `*` / `?` patterns), `aliases` and `grammar`.

## Environment variables

- `VR_IDE_CONFIG_DIR`: replaces `~/.config/vr-ide`.
- `VR_IDE_STATE_DIR`: replaces `~/.local/state/vr-ide`.
