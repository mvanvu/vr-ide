# Slash commands

Open the command window with `F1` (anywhere) or `space` `space` (read mode), then type `/`.
The list shows matching commands with their arguments.

- `Tab` completes the command name, then its argument (paths, theme names, settings, and so on).
- Several matches: `Tab` fills in what they share, then lists them. Step with `Tab` / `shift+tab`
  or `up` / `down`. `Enter` takes one without running it. `Esc` goes back.
- `Enter` runs the command. A wrong command or argument shows an error and keeps your text.
- `Esc` closes the window.
- Without `/` the window is the command palette.

## Running and terminals

- `/run <command>` types the command and `Enter` into the active terminal. If none is free, it
  opens a new terminal tab.
- `/term right` and `/term bottom` move the terminal panel for this session. Set
  `terminal_position` in `settings.toml` to keep it.
- A new terminal: the `+` in the panel, or `ctrl+n` in a focused terminal. Close it with its `x`
  or `ctrl+w`.

## Workspaces

- `/ws open <folder>` opens that folder alone. `/ws open <file>.vr-workspace` opens the folders
  the file lists.
- Opening asks before it closes terminals or drops unsaved files. Cancel leaves everything as it was.
- `/ws add <folder>` adds a folder and closes nothing. Nested or duplicate folders are refused.
- `/ws save` saves to the workspace's own file. It refuses if that file changed since you opened it.
- `/ws recent <n>` opens a recent workspace.
- `/q!` quits without asking about unsaved files. A copy goes to the recovery folder.

## Restart

`/reload` restarts vr-ide on the installed build (for example after `scripts/install.sh`).
It keeps your files, layout and terminals, and runs each simple terminal command again
(such as `npm run dev`). `/reload-file` re-reads the active file from disk.

## Settings

- `/theme <name>` changes the theme for this session. Set `theme` in `settings.toml` to keep it.
- `/set <name> <value>` changes one setting for this session. The file is not written.
- `/config` and `/keymap` open `settings.toml` and `keymap.toml`. A missing file is created with
  every line commented out.
- Saving either file applies it at once. A file with an error changes nothing and shows the error.
- `/keys` shows the keys in use in a read-only tab.
- `/lang en` or `/lang vi` switches the interface language and saves it. `/lang <id>` highlights
  the file as that language until the tab closes.

## Files and text

- `/rename <name>` renames the active file. `/copy-relpath` copies its path inside the workspace.
- `/recent` lists the last 20 files. `/recent 3` opens the third. `/recent main.rs` opens the
  newest match.
- `/sort`, `/unique`, `/trim`, `/indent` work on the selected lines. `/upper` and `/lower` work on
  the selection. With no selection they use the whole file.
- These need edit mode (`ctrl+i`) and are one undo step.
- `/indent 2|4|tab` re-indents the file. `/eol lf|crlf` converts line breaks.

## Git (read only)

- The gutter marks lines that differ from git. The status bar shows the branch and `↑n ↓n`.
- `git_inline_blame = true` shows the author and age after the cursor line. It is off by default.
- `shift+f2` toggles a blame column (author and date) for the session.
- Stage, commit and push in a terminal tab.

## All commands

<!-- slash-commands:start (generated from the registry; a test checks it) -->
| Command | What it does |
|---|---|
| `/save-as [path]` | Save under another name (no path: the Save As prompt) |
| `/reload-file` | Reload the file from disk |
| `/rename <name>` | Rename the file on disk (the tab follows) |
| `/copy-path` | Copy the file's full path |
| `/copy-relpath` | Copy the path within its workspace folder |
| `/recent [n\|name]` | Open a recent file (no argument: list them) |
| `/sort` | Sort the selected lines (none: the file) |
| `/unique` | Drop repeated lines (selection or file) |
| `/upper` | Upper-case the selection (or the file) |
| `/lower` | Lower-case the selection (or the file) |
| `/trim` | Drop trailing spaces (selection or file) |
| `/indent 2\|4\|tab` | Re-indent; set the file's indent unit |
| `/eol lf\|crlf` | Convert the file's line breaks |
| `/lang en\|vi\|<id>` | Interface language (en, vi; kept in settings.toml), or highlight the file as language <id> |
| `/term right` | Terminal panel on the right, for this session |
| `/term bottom` | Terminal panel at the bottom, for this session |
| `/run <command>` | Type the command and Enter into the terminal (opens one) |
| `/ws add <folder>` | Add a folder to the workspace |
| `/ws remove [root]` | Remove a workspace folder (default: the active file's) |
| `/ws save [file]` | Save the workspace folders to a .vr-workspace file |
| `/ws open <folder\|file>` | Open a folder or a .vr-workspace file as the workspace |
| `/ws recent [n]` | Open a recent workspace (no number: list them) |
| `/theme synthwave\|dracula\|dark\|light` | Switch the colour theme for this session |
| `/hidden` | Show or hide hidden files in the explorer |
| `/ignored` | Show or hide ignored files in the explorer |
| `/set <name> <value>` | Change a setting for this session |
| `/config` | Open settings.toml (made when missing) |
| `/keymap` | Open keymap.toml (made when missing) |
| `/keys` | Show the key table (read-only tab) |
| `/help` | List the slash commands |
| `/reload` | Restart vr-ide; files and terminals reopen, running commands run again |
| `/q` | Quit (asks about unsaved files) |
| `/q!` | Quit, discarding unsaved changes (copy kept in recovery) |
<!-- slash-commands:end -->

## Launch flags

```
vr-ide [--tui] [<dir>|<file>]...      open folders and files
vr-ide [--tui] <file>.vr-workspace    open a workspace file (alone)
vr-ide [--tui] --session              reopen the last session
vr-ide --install-desktop              add the app-menu entry (alone)
vr-ide --uninstall-desktop            remove it (alone)
```

- `--tui` runs the editor in the terminal.
- Without `--tui`, vr-ide opens its own window when a display is available. Otherwise it runs in
  the terminal.

## Disk Cleanup

Run "Disk Cleanup…" (`cleanup.open`) from the palette, or use the **Disk Cleanup** button on the
welcome screen. It has no default key. It works on this machine only.

The view scans first and removes nothing until you confirm.

| Key | Does |
|---|---|
| `up` / `down`, `PageUp` / `PageDown`, `Home` / `End` | move |
| `space` | check a row |
| `a` | check or clear the whole category |
| `Enter` | remove the checked rows (asks first) |
| `c` | remove every row that can be checked (asks first) |
| `r` | scan again |
| `s` or `Esc` | stop a running removal |
| `Esc` | close |

The mouse works on rows and buttons. See [cleanup.md](cleanup.md) for what each category is.

## Calendar

The welcome screen has a calendar card.

- Click `‹` or `›` for the previous or next month.
- Click the month and year to open a month picker.
- Click **Today** to go back.
- Click a day to see its lunar date and almanac notes.

Palette commands, with no default key: `calendar.prev_month`, `calendar.next_month`,
`calendar.choose_month`, `calendar.today`. The calendar covers 1800 to 2199.
