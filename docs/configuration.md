# Configuration

| File | What it holds |
|---|---|
| `~/.config/vr-ide/settings.toml` | Tab width, theme, explorer options, terminal options, language, window font. Defaults: `crates/vr-config/defaults/settings.toml` |
| `~/.config/vr-ide/keymap.toml` | Key overrides. See [keymap.md](keymap.md) |
| `~/.config/vr-ide/languages.toml` | File patterns to language. See [languages.md](languages.md) |

All files are optional. A bad entry shows a notice and the rest still applies. Saving a file while
vr-ide runs applies it at once; `/config` and `/keymap` open them.

Common settings:

- `theme`: `synthwave` (default), `dracula`, `dark`, `light`.
- `language`: `"en"` or `"vi"` (`/lang en`, `/lang vi` switch it at once).
- `scrollback`, `terminal_height_percent`, `terminal_position`, `terminal_width_percent`: the terminal panel.
- `terminal_pass_nul`: send NUL (`ctrl+space`) to terminal programs (off).
- `git_inline_blame`: show blame for the cursor line (off).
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
| `font_family` | `""` | Font family name. Empty is the system monospace font |
| `font_size` | `11.0` | Size in points, 6 to 72 |
| `line_height` | `1.2` | Row height as a multiple of the font size, 1.0 to 2.0 |

```toml
# ~/.config/vr-ide/settings.toml
font_family = "JetBrains Mono"
font_size = 12.0
line_height = 1.3
```

A font that is not installed gives a warning and the system font. A value out of range is reported
and the default stays.

## Syntax highlighting

Files are coloured by language with the theme's colours. Supported: PHP, Blade, Twig, JavaScript
(and JSX), TypeScript, TSX, Vue, HTML, CSS, SCSS, Dart, Go, Python, Rust, JSON, YAML, TOML, Markdown
and XML. Code embedded in a file (for example `<script>` in HTML) is coloured too. Unknown file
types open as plain text. The full list is in [languages.md](languages.md).

`languages.toml` maps file names to languages:

```toml
# ~/.config/vr-ide/languages.toml
[javascript]
extensions = ["js", "mjs", "cjs", "jsx", "es6"]   # also colour .es6 files as JavaScript

[php]
files = ["*.ctp"]                                  # CakePHP templates
```

Each table can set `extensions` (without the dot), `files` (names or `*` / `?` patterns), `aliases`
and `grammar`.

## Environment variables

- `VR_IDE_CONFIG_DIR`: replaces `~/.config/vr-ide`.
- `VR_IDE_STATE_DIR`: replaces `~/.local/state/vr-ide`.
