# Using vr-ide

Keys: [keymap.md](keymap.md). Slash commands: [commands.md](commands.md). Press `F1` for the command palette, which lists every command with its key.

## Quick start

```sh
vr-ide              # open the current directory as the project root
vr-ide <dir>        # open <dir>
vr-ide <file>       # open <file>; the project root is its enclosing git root
vr-ide --session    # reopen the last session
vr-ide --tui        # always run in the terminal
```

- The explorer starts hidden. `ctrl+e` shows it; arrows move, `enter` opens.
- A file opens in **read mode** (`READ` in the status bar): you can move, select, copy, find and
  save, but typing does nothing. `ctrl+i` switches to edit mode (`EDIT`); `esc` goes back.
  A file made with `ctrl+n` opens ready to type.
- `space` `space` in read mode opens Go to File. `tab` moves focus to the next part.
- `ctrl+q` quits. Closing the window does the same. Unsaved files are asked about first.
- vr-ide needs an interactive terminal in `--tui`; the window does not.
- A missing path prints a message and exits with status 2.

The **project root** is the folder the explorer shows. Project search and Go to File work inside it.

`vr-ide --session` reopens the workspace folders, open tabs (cursor, scroll, mode), explorer state
and terminal panel. Terminals start as fresh shells; nothing is re-run. The session is saved on quit
and after changes to `~/.local/state/vr-ide/session.toml`. Plain `vr-ide <path>` never reads or
writes it.

### Welcome screen

With no file open, the welcome screen shows your project, recent files and workspaces, a
resource monitor (CPU, RAM, swap, disk), a **Disk Cleanup** button and a Vietnamese solar/lunar
calendar. `‹` and `›` change the month; a click on a day shows its almanac
([details](commands.md#calendar)). The monitor runs only while the screen is visible. The disk meter
turns to a warning colour under 15 % free and an error colour under 5 %.

## Starting without a folder

`vr-ide --session` starts with no folder when there is no saved session. Then:

- The welcome screen shows `No folder open` and a `+ Add workspace` button (`shift+f1`).
- **Add workspace** opens a folder picker. The folder is added like `/ws add <folder>` does. Nothing
  already open is closed.
- Terminals start in your home folder. Project search, replace, New File and New Folder ask you to
  add a folder first (`/ws open` or `/ws add`).

### Folder picker

| Task | Key or mouse |
|---|---|
| Move | `up` / `down` / `pageup` / `pagedown`, or the wheel |
| Go into the folder | `enter`, or double click |
| Go up one level | `backspace` with the input empty, or `enter` on `..` |
| Filter | type part of a name; a typed `.` shows hidden folders |
| Type a path | text with `/` or `~`, then `enter` |
| Choose the folder shown | `ctrl+o`, or `[Open this folder]` |
| Show / hide hidden folders | `ctrl+t` |
| Cancel | `esc` |

## Workspace (several folders)

- `vr-ide dir1 dir2 …` opens each folder as a root of one workspace.
- `vr-ide team.vr-workspace` opens the folders listed in that file (give it alone).
- The explorer shows one node per folder. A folder that is gone is marked `(missing)`.
- Copy and paste work across folders. Moving between workspace folders is refused.
- `/ws add`, `/ws remove`, `/ws save`, `/ws open` and `/ws recent` change the folders
  ([commands.md](commands.md)).
- `/ws open` switches the window to other folders. It asks before closing open terminals, then about
  unsaved files.
- A folder inside a workspace folder (or one that contains one) cannot be added, and neither can a
  folder that is already there.

## Files and tabs

| Task | Keys |
|---|---|
| Open a file by path | `ctrl+o` |
| Go to File (fuzzy) | `ctrl+p`, or `space` `space` in read mode |
| New file (created on disk at once) | `ctrl+n` |
| Save / Save As | `ctrl+s` / `ctrl+shift+s` |
| Reload the file from disk | palette: Reload File from Disk |
| Restart vr-ide on the same files | palette: IDE: Reload |
| Close the tab | `ctrl+w`, or click its `x` |
| Next / previous tab | `f9` / `shift+f9` |
| Show the file in the explorer | `ctrl+k`, or double click its tab |

Closing a tab with unsaved changes asks: Save, Discard or Cancel. Discard keeps a copy in the
[recovery folder](troubleshooting.md#recovery).

## Editing

Files open in read mode so a stray key never changes them. `ctrl+i` edits, `esc` goes back to
reading. In edit mode `tab` / `shift+tab` indent and outdent.

| Task | Keys |
|---|---|
| Edit mode / read mode | `ctrl+i` / `esc` |
| Undo / redo | `ctrl+z` / `ctrl+y` |
| Copy / cut / paste | `ctrl+c` / `ctrl+x` / `ctrl+v` |
| Select all | `ctrl+a` |
| Extend the selection | `shift` with the arrows, `home`, `end`, `pageup`, `pagedown` |
| Move by word / to file start or end | `ctrl+left` `ctrl+right` / `ctrl+home` `ctrl+end` |
| Delete line / duplicate line | `ctrl+d` / `ctrl+l` |
| Move line up / down | `ctrl+up` / `ctrl+down` |
| Toggle line comment | `ctrl+/` |
| Go to Line (`42` or `42:7`) | `ctrl+g` |

## Find and replace

`ctrl+f` opens one find box. Its scope is **File** (default) or **Project**; press `ctrl+f` again
in the box to switch. Matches are highlighted in the editor.

| Task | Keys |
|---|---|
| Next / previous match | `f4` / `shift+f4` |
| Move in the result list | `up` / `down` / `pageup` / `pagedown` |
| Go to the selected match | `enter` |
| Replace in the box's scope | `ctrl+r` |
| Search / replace in the active workspace folder | `ctrl+shift+f` / `ctrl+shift+r` |
| Switch between find and replace fields | `tab` / `shift+tab` |
| Close the box | `esc` |

| Query | Searches for |
|---|---|
| `foo` | the text `foo`, case-sensitive |
| `foo/i` | `foo`, ignoring case |
| `/fo+/` | the regular expression `fo+` |
| `/fo+/i` | the regular expression, ignoring case |
| `a\/b` | the text `a/b` |

In Project scope press `enter` to search. Results appear grouped by file. Files matched by
`.gitignore` are skipped; hidden files are searched.

Replacing across files is always previewed first:

1. Fill in the search and the replace field, then press `enter` in the replace field.
2. The box lists a preview per file. Nothing is written yet. `space` checks or unchecks a file.
3. Press `enter`, then choose Replace (Cancel is the default). `esc` closes the preview.

Open files change in their buffer as one undoable edit and are not saved for you. A file that
changed on disk after the preview is left alone.

## Explorer

| Task | Keys |
|---|---|
| Show and focus / hide | `ctrl+e` |
| Focus the explorer | `ctrl+b` |
| Reveal the active file | `ctrl+k` |
| Back to the editor | `esc` |
| Open a file / toggle a folder | `enter` |
| New file or folder | `ctrl+n` |
| Rename | `f2` |
| Delete (asks, moves to the system trash) | `delete` |
| Copy / cut / paste | `ctrl+c` / `ctrl+x` / `ctrl+v` |
| Show / hide hidden files, ignored files | `ctrl+h` / `ctrl+f6` |
| Search / replace in the folder under the cursor | `ctrl+shift+s` / `ctrl+shift+r` |
| Go to File in that folder | `space` `space` |

Copy, move and rename never overwrite an existing item. Ignored files are shown dimmed; set
`show_ignored = false` to hide them. Names are coloured by kind.

A right click opens a menu with New, Rename, Copy, Cut, Paste and Delete. On a folder it also has
**Search in Folder** and **Replace in Folder**. With several workspace folders, a root row has
**Remove Folder from Workspace** (your files stay).

## External changes

If an open file changes on disk:

- No unsaved changes in the tab: it reloads by itself.
- Unsaved changes: a prompt asks **Reload** (your text is copied to the recovery folder first) or
  **Keep mine**.
- When you save a file that changed on disk, vr-ide asks **Keep mine**, **Reload** or **Cancel**
  (default). It never overwrites someone else's version silently.

## Quit guard

`ctrl+q` quits at once when everything is saved. Otherwise it lists unsaved files and offers Save
all, Discard or Cancel. It is always one question: running terminals and a running
[Disk Cleanup](cleanup.md) are named in the same dialog. When the dialog names running work, it
starts on **Cancel**. Quitting hangs up every terminal's program.

## Terminal

``ctrl+` `` opens a terminal panel under the editor, running your `$SHELL` in the project root.
Press it again to hide the panel; the shells keep running. Switching workspace closes terminals
(it asks first).

- A focused terminal gets every key, so `vim` or `htop` work as usual. vr-ide keeps only
  ``ctrl+` ``, `F1`, `ctrl+f7` (panel position), `ctrl+f8` / `ctrl+f9` (panel size), `F11` (full screen),
  `ctrl+n` (new terminal) and `ctrl+w` (close terminal).
- `+` after the tabs opens a terminal; `x` closes one. `f8` / `shift+f8` switch tabs. Drag a tab to
  reorder, drag the tab bar to resize.
- `ctrl+f7` or `/term right` / `/term bottom` moves the panel. `terminal_position = "right"` keeps it.
- `F11` gives the active terminal the whole window; `F11` again restores the layout.
- When a program exits: "[process exited N] — Enter to restart, ctrl+w to close".
- `shift+pageup` / `shift+pagedown` and the wheel scroll back (`scrollback`, 10 000 lines).
  Hold `shift` to select text in programs that use the mouse.
- Drag to select and copy. `ctrl+shift+c` copies, `ctrl+shift+v` pastes.
- The panel follows the theme colours.
- Without the kitty protocol, ``ctrl+` `` arrives as NUL, the same as `ctrl+space`, so programs
  never see `ctrl+space`. Set `terminal_pass_nul = true` if a program needs it.

### Links in terminal tabs

`ctrl+click` opens the link under the pointer. A plain click behaves as usual.

| What you click | What happens |
|---|---|
| An `http` / `https` URL | opens in the browser |
| An OSC 8 link (`http`, `https`, `file`) | the same; the first click shows the target, the next opens it |
| `path`, `path:line` or `path:line:col` | opens the file in the editor at that line |

Other schemes do nothing. In a terminal running `ssh`, `mosh`, `docker` or `kubectl`, only URLs
open.

## SSH connections in the explorer

The explorer's **SSH** section lists saved connections to Linux servers. Click `+` to add one
(host, user, password or key file, start folder), then click its row to connect. The server's
folder fills the explorer and a terminal on the server opens. Editing, search and git run on the
server. vr-ide uses your system `ssh`, so `~/.ssh/config`, keys and known hosts apply. A new host
key is confirmed in a dialog.

Passwords and passphrases are kept in the system keyring. After a restart the rows come back
disconnected. The row menu has New Terminal, Disconnect, Edit and Remove.

vr-ide installs one small helper in `~/.vr-ide-server` on the server and nothing else. Remove it
with **Remove…** or by deleting the folder. More: [remote.md](remote.md).

## Git

In a git repository the gutter marks changed lines and the status bar shows the branch with
`↑n ↓n`. Set `git_inline_blame = true` for blame on the cursor line. `shift+f2` shows or hides a blame
column. On a server, git runs there. vr-ide only reads the repository; use a terminal tab to
stage, commit, push or pull.

## Disk Cleanup

Open it with **Disk Cleanup…** in the palette or the welcome-screen button. It lists what builds
and tools leave on disk and removes nothing until you confirm. This machine only. See
[cleanup.md](cleanup.md).

## Clipboard

Copy and paste use the system clipboard. In the terminal without a display (SSH, console), copying
uses OSC 52, so the text goes to your local terminal's clipboard. Paste there returns the last text
copied inside vr-ide; use your terminal's own paste for text from other programs.

## Window and terminal

vr-ide opens its own window (X11 or Wayland) when a display is available and `--tui` is not given.
Otherwise it runs in the terminal (SSH, a console, or a build without the window). If the window
cannot open, it prints why and runs in the terminal.

- Closing the window is the same as `ctrl+q`. `SIGTERM` and `ctrl+c` in the starting shell do the
  same. Closing the starting terminal leaves the window open.
- Started from a shell, the window keeps that shell busy; add `&` to get the prompt back.
- Every key your system delivers reaches the window ([keymap.md](keymap.md)). `super` (`cmd`)
  chords cannot be bound.
- Vietnamese and other input methods (IBus, Fcitx) work; the text being composed shows at the cursor.
- The window font is set with `font_family`, `font_size` and `line_height`
  ([configuration.md](configuration.md#window-font)).
