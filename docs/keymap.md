# Keymap

Each command has one key. No default uses `alt`. Most defaults are `ctrl` plus a letter, or an F key.
Press `f1` to open the palette, which lists every command with its key. Slash commands are in
[commands.md](commands.md).

A terminal without the kitty keyboard protocol (`--tui`) cannot send `ctrl+shift+f`,
`ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i`. A startup notice lists them, and the palette runs
their commands. The window sends every key (see [Keys in the window](#keys-in-the-window)).

## Read mode and edit mode

A file opens in **read mode**. Moving, selecting, copying, find, save and the palette work.
Typing and other text changes show "Read mode: ctrl+i to edit". The status bar shows `READ` or `EDIT`.
A tab goes back to read mode when the editor gets the keys again.

| Mode | Key | Does |
|---|---|---|
| Read | `ctrl+i` | enter edit mode |
| Read | `space` `space` | open Go to File (like `ctrl+p`) |
| Read | `tab` | focus the next part: editor, explorer, terminal |
| Edit | `tab` / `shift+tab` | indent / outdent |
| Edit | `esc` | back to read mode |

Without the kitty protocol, use `f1` then Enter Edit Mode.

## Default keys

### Global

| Command | Title | Key |
|---|---|---|
| `app.palette` | Command Palette | `f1` |
| `app.quit` | Quit | `ctrl+q` |
| `file.goto` | Go to File | `ctrl+p` (read mode: `space` `space` too) |
| `file.open` | Open File | `ctrl+o` |
| `file.save` | Save | `ctrl+s` |
| `file.save_as` | Save As | `ctrl+shift+s` |
| `file.close` | Close File | `ctrl+w` (a focused terminal closes itself; an SSH tab closes only itself) |
| `explorer.new_file` | Explorer: New File | `ctrl+n` (creates the file on disk; a focused terminal opens a new terminal; an SSH tab opens another SSH tab) |
| `tab.next` | Next Tab | `f9` |
| `tab.prev` | Previous Tab | `shift+f9` |
| `explorer.toggle_focus` | Explorer: Toggle and Focus | `ctrl+e` |
| `explorer.focus` | Explorer: Focus | `ctrl+b` |
| `explorer.reveal` | Explorer: Reveal Active File | `ctrl+k` |
| `explorer.toggle_hidden` | Explorer: Toggle Hidden Files | `ctrl+h` |
| `explorer.toggle_ignored` | Explorer: Toggle Ignored Files | `ctrl+f6` |
| `search.workspace_folder` | Search in Workspace Folder | `ctrl+shift+f` (project search limited to the active file's workspace folder) |
| `search.replace_workspace_folder` | Replace in Workspace Folder | `ctrl+shift+r` (the same with the replace row) |
| `terminal.toggle` | Terminal: Toggle Terminal | ``ctrl+` `` |
| `terminal.hide` | Terminal: Hide Terminal | `shift+f12` |
| `terminal.next` | Terminal: Focus Next Terminal | `f8` |
| `terminal.prev` | Terminal: Focus Previous Terminal | `shift+f8` |
| `terminal.grow` | Terminal: Increase Panel Size | `ctrl+f8` |
| `terminal.shrink` | Terminal: Decrease Panel Size | `ctrl+f9` |
| `terminal.toggle_position` | Terminal: Toggle Panel Position | `ctrl+f7` (bottom or right, this session; `terminal_position` in settings keeps it) |
| `terminal.full_screen` | Terminal: Toggle Full Screen | `f11` (the active terminal or SSH tab fills the window; `f11` again goes back. In `--tui`, use `f1` if your terminal keeps F11) |
| `editor.toggle_blame` | Toggle Blame Annotations | `shift+f2` |
| `terminal.new` | Terminal: New Terminal | `ctrl+n` in a focused terminal only |
| `terminal.close` | Terminal: Close Terminal | `ctrl+w` in a focused terminal only (asks first while a program runs) |
| `focus.editor` | Focus Editor | `f3` (not taken from a focused terminal) |
| `workspace.add_workspace` | Workspace: Add Workspace… | `shift+f1` (folder picker; adds a folder, closes nothing) |

The terminal panel on the right takes `terminal_width_percent` (40 % by default) of the editor
column. Drag its left edge to resize. Under 60 columns it moves to the bottom.

### `[editor]`

| Command | Title | Key |
|---|---|---|
| `editor.edit_mode` | Enter Edit Mode | `ctrl+i` |
| `edit.undo` | Undo | `ctrl+z` |
| `edit.redo` | Redo | `ctrl+y` |
| `edit.copy` | Copy | `ctrl+c` |
| `edit.cut` | Cut | `ctrl+x` |
| `edit.paste` | Paste | `ctrl+v` |
| `edit.select_all` | Select All | `ctrl+a` |
| `edit.delete_line` | Delete Line | `ctrl+d` |
| `edit.duplicate_line` | Duplicate Line | `ctrl+l` |
| `edit.move_line_up` | Move Line Up | `ctrl+up` |
| `edit.move_line_down` | Move Line Down | `ctrl+down` |
| `edit.outdent` | Outdent | `shift+tab` |
| `edit.toggle_comment` | Toggle Line Comment | `ctrl+/` |
| `editor.read_mode` | Enter Read Mode | `escape` |
| `nav.goto_line` | Go to Line | `ctrl+g` |
| `find.open` | Find | `ctrl+f` (in the box it switches File and Project scope; see [The find box](#the-find-box)) |
| `find.next` | Find Next | `f4` |
| `find.prev` | Find Previous | `shift+f4` |
| `find.replace_open` | Replace | `ctrl+r` (File scope switches to edit mode; `enter` in the replace field asks One / All / Cancel) |

### `[explorer]`

| Command | Title | Key |
|---|---|---|
| `explorer.rename` | Explorer: Rename | `f2` |
| `explorer.new` | Explorer: New File or Folder | `ctrl+n` |
| `explorer.delete` | Explorer: Delete | `delete` (asks first, then moves to the system trash) |
| `explorer.copy` | Explorer: Copy | `ctrl+c` |
| `explorer.cut` | Explorer: Cut | `ctrl+x` |
| `explorer.paste` | Explorer: Paste | `ctrl+v` |
| `explorer.search_folder` | Explorer: Search in Folder | `ctrl+shift+s` while the explorer has the keys; also the right-click menu |
| `explorer.replace_folder` | Explorer: Replace in Folder | `ctrl+shift+r` while the explorer has the keys; same menu |
| `explorer.goto_file` | Explorer: Go to File in Folder | `space` `space` while the explorer has the keys (built in; in `--tui` without the kitty protocol use `f1`) |

### `[palette]`

No keymap entries. Its keys are built in (see below).

### `[terminal]`

A focused terminal sends every key to its program except eight: ``ctrl+` ``, `f1`, `ctrl+f7`,
`ctrl+f8`, `ctrl+f9`, `f11`, `ctrl+n` (new terminal) and `ctrl+w` (close this terminal). Keys such
as `ctrl+s`, `ctrl+p` or `f8` go to the program. Add your own keys to `[terminal]` to take them.

An SSH tab follows the same rules. `ctrl+n` opens another SSH tab on the connection. `ctrl+w`
closes only that tab. To leave an SSH tab: `f11`, then `f1` and a focus command, or click.

| Panel | ``ctrl+` `` does |
|---|---|
| hidden | shows the panel and focuses it (starts a terminal if none runs) |
| shown | hides the panel; terminals keep running |

To leave a terminal with the panel shown, click the editor.

Without the kitty protocol, ``ctrl+` `` arrives as NUL, the same byte as `ctrl+space`. vr-ide
treats NUL as ``ctrl+` ``. Set `terminal_pass_nul = true` to send it to the program instead.

### Commands without a default key (palette only)

| Command | Title |
|---|---|
| `file.reload` | Reload File from Disk |
| `ide.reload` | IDE: Reload (also `/reload`) |
| `file.save_overwrite` | Save (overwrite) |
| `search.project` | Search in Project (`ctrl+f` twice does the same) |
| `search.replace_project` | Replace in Project |
| `search.next_result` | Search: Next Result |
| `search.prev_result` | Search: Previous Result |
| `find.replace_one` | Replace One |
| `find.replace_all` | Replace All |
| `explorer.new_folder` | Explorer: New Folder |
| `explorer.toggle` | Explorer: Toggle |
| `explorer.move` | Explorer: Move |
| `edit.indent` | Indent (`tab` in edit mode) |
| `focus.cycle` | Focus Next Part (`tab` in read mode) |
| `workspace.add_folder` | Workspace: Add Folder… (opens `/ws add `) |
| `workspace.remove_folder` | Workspace: Remove Folder (files on disk are never touched) |
| `workspace.save_as` | Workspace: Save As… (opens `/ws save `) |
| `workspace.open` | Workspace: Open… (opens `/ws open `) |
| `workspace.open_recent` | Workspace: Open Recent (opens `/ws recent `) |
| `calendar.prev_month` | Calendar: Previous Month |
| `calendar.next_month` | Calendar: Next Month |
| `calendar.choose_month` | Calendar: Choose Month… |
| `calendar.today` | Calendar: Today |

A new terminal has no palette entry: use the panel's `+`, or `ctrl+n` in a focused terminal.

## The find box

`ctrl+f` opens a box under the tab bar. Its scope is **File** (the active file) or **Project**
(every workspace folder). `ctrl+f` again switches the scope and keeps your text. With no file open,
it opens on the project.

| Query | Searches for |
|---|---|
| `foo` | the text `foo`, case-sensitive |
| `foo/i` | the text `foo`, ignoring case |
| `/fo+/` | the regular expression `fo+` |
| `/fo+/i` | the regular expression, ignoring case |
| `a\/b` | the text `a/b` |

A bad regular expression is shown and nothing is searched. For whole words use `/\bfoo\b/`.
A one-line selection becomes the query when the box opens.

- **File scope** lists every match and follows your typing.
- **Project scope** searches on `enter` and lists results by file.

## Built-in keys (not in the keymap file)

| Where | Keys |
|---|---|
| Editor | Arrows move. `home` / `end`: line start / end. `ctrl+home` / `ctrl+end`: document start / end. `pageup` / `pagedown`: one screen. `ctrl+left` / `ctrl+right`: by word. Hold `shift` to select. |
| Everywhere | `esc` dismisses the notice shown |
| Tab bar | Click switches tab. Double click also reveals the file in the explorer. |
| Explorer | `up` / `down`, `pageup` / `pagedown`, `home` / `end` move (`shift` extends the selection). `right` expands, `left` collapses. `enter` opens or toggles. `tab` focuses the next part. `esc` returns to the editor. |
| Explorer menu | Right click a row to open it. `up` / `down` move, `enter` runs, `esc` closes. |
| Palette | `up` / `down`, `pageup` / `pagedown` move. `enter` runs. `esc` closes. |
| Welcome calendar | Click to change month or day. See [Calendar](commands.md#calendar). |
| Dialogs | `left` / `right` / `tab` / `shift+tab` choose a button. `enter` confirms. `esc` cancels. A held `enter` never confirms. The Unknown Host Key dialog starts on Cancel; move to Accept, then `enter`. |
| Find box, File scope | `up` / `down` move in the list. `enter` goes to the match. `shift+enter` selects the previous match. `tab` switches field. `esc` closes the box. |
| Find box, Project scope | `tab` switches field. `enter` searches, opens a result, or confirms a replace preview. `space` checks a preview row. `esc` closes the preview, then the box. |
| Terminal | `shift+pageup` / `shift+pagedown` scroll back. `ctrl+shift+c` copies. `ctrl+shift+v` pastes. After the program exits, `enter` starts a new shell and `ctrl+w` closes the tab. `ctrl+click` opens a link or a `path:line` file reference. |
| Folder picker | `up` / `down` move. `enter` goes into a folder. `backspace` on empty input goes up. Typing filters. `ctrl+o` picks the folder shown. `ctrl+t` shows hidden folders. `esc` cancels. |

A key you bind in a context wins over that context's built-in key.

## Keys in the window

In the window, every key the system delivers reaches vr-ide. The limits of legacy terminals above
do not apply. The default keys are the same in both. `super` / `cmd` chords are ignored.

Do not bind keys the system keeps for itself:

| System | Examples |
|---|---|
| GNOME / Linux desktops | `super` chords, `alt+tab`, `ctrl+alt+arrows`, `alt+f4` |
| macOS | `cmd+q`, `cmd+tab`, `cmd+space` |
| Windows | the `win` key, `alt+tab`, `ctrl+alt+del` |

## Overriding keys

Create `~/.config/vr-ide/keymap.toml` (or `$VR_IDE_CONFIG_DIR/keymap.toml`). Only the keys you list
change.

```toml
# Global key (works unless the focused panel binds the same key).
"f5" = "file.reload"
"ctrl+t" = "search.project"

# Remove a built-in binding: an empty command name.
"ctrl+q" = ""

# Context tables: editor | explorer | palette | terminal.
[editor]
"ctrl+k" = "edit.delete_line"

[explorer]
"f5" = "explorer.reveal"
```

A line can also name its context inline: `"f2" = { command = "explorer.rename", when = "explorer" }`.

The focused context's table is checked first, then the global keys.

Key spelling:

- Modifiers `ctrl`, `shift`, `alt` in any order, joined with `+`.
- The key is a letter, digit or symbol (`"ctrl+/"`), `f1`..`f24`, `enter`, `escape`, `tab`,
  `backspace`, `delete`, `insert`, `home`, `end`, `pageup`, `pagedown`, `up`, `down`, `left`,
  `right`, `space`, or `plus`.
- Write the plus key as `plus`: `"ctrl+plus"`.
- With `ctrl` or `alt`, a shifted symbol uses `shift` plus its base key: `ctrl+{` is `ctrl+shift+[`.
- A binding is one key. `"ctrl+x s"` is invalid and skipped.
- Quotes are optional around a plain word (`f2 = "explorer.rename"`).

An unknown command or invalid key is reported at startup. The rest of the file still applies.
