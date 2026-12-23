# Using vr-ide

Keys: [keymap.md](keymap.md). Slash commands: [commands.md](commands.md). `F1` opens the command palette with every command and its key.

## Quick start

Commands and basic keys are in the [README](../README.md#quick-start). Also:

- `vr-ide <file>` makes the file's git root the project root.
- Every file opens ready to type.
- Unsaved files are asked about before quitting.
- A missing path prints a message and exits with status 2.

The **project root** is the folder the explorer shows. Search and Go to File work inside it.

`vr-ide --session` restores folders, tabs, explorer and terminal panel (terminals start fresh). It is saved in `~/.local/state/vr-ide/session.toml`. Plain `vr-ide <path>` never touches it.

### Welcome screen

With no file open and the Explorer and Changes hidden, a welcome screen shows your project, the keys to start with, your recent workspaces and files and a resource monitor.
It stays with the terminal panel, but hides when the find box is open next to it.

When the welcome screen is hidden and no file is open, the empty editor goes away too. The terminal fills its space. With no terminal, the Explorer or Changes list fills the window. Opening a file brings the editor back.

## Starting without a folder

`vr-ide --session` with no saved session starts with no folder.

- Click `+ Add workspace` (Explorer or welcome screen) to pick a folder.
- Terminals start in your home folder.
- Search, replace, New File and New Folder ask you to add a folder first (`+ Add workspace` in the Explorer).

### Folder picker

| Task | Key or mouse |
|---|---|
| Move | `up` / `down` / `pageup` / `pagedown`, or the wheel |
| Go into the folder | `enter`, or double click |
| Go up one level | `backspace` with the input empty, or `enter` on `..` |
| Filter | type part of a name |
| Type a path | text with `/` or `~`, then `enter` |
| Choose the folder shown | `ctrl+o`, or `[Open this folder]` |
| Show / hide hidden folders | `ctrl+t` |
| Cancel | `esc` |

## Workspace (several folders)

- `vr-ide dir1 dir2 …` opens each folder as a root of one workspace.
- `vr-ide team.vr-workspace` opens the folders listed in that file.
- The explorer's **WORKSPACES** section shows each folder with its tree. Click a folder to fold or unfold it.
- Click `+` on the WORKSPACES line to add a folder.
- A missing folder is marked `(missing)`.
- Copy and paste work across folders. Moving between them is refused.
- Right-click a folder at the top of the tree: **Add Folder to Workspace…** picks one more folder;
  **Remove Folder from Workspace** takes that folder out (nothing on disk changes; the last folder
  stays).

### SSH hosts and tips

The welcome screen lists your saved SSH hosts under the recent workspaces, one per line. A connected host is marked `●`.

- Click a host line to connect to it.
- Click `Connect SSH…` (next to `+ Add workspace`, with no folder open) to add a connection.
- One tip line shows a key from your keymap; it changes on each start.

### Moving with the keyboard

On the welcome screen, `up` and `down` move through the workspace and host lines and `enter` opens the selected one. A list longer than the screen scrolls as you move.

### Recent workspaces

The welcome screen lists your recent workspaces, one per line. The open one is marked `●`.
A folder that is gone is dimmed and marked `(missing)`.

- A workspace of several folders shows the first folder and how many more there are, such as `api +4`. The status line shows it the same way.
- Adding or removing a folder updates the workspace's own line.
- A line is left out when a newer line has all its folders and none of them is missing.
- Click a line to open that workspace.
- Opening another workspace asks before it closes terminals or drops unsaved files. Cancel leaves everything as it was.
- Adding a folder that is already open only shows a notice.

## Files, editing and explorer

All keys are in [keymap.md](keymap.md); the palette (`F1`) lists them too. The main ones:

| Task | Keys |
|---|---|
| Open a file by path / Go to File | `ctrl+o` / `ctrl+p` |
| New file / Save / Save As | `ctrl+n` / `ctrl+s` / `ctrl+shift+s` |
| Close tab / next / previous | `ctrl+w` / `f9` / `shift+f9` |
| Go to Line (`42` or `42:7`) | `ctrl+g` |
| Show the explorer / reveal the active file | `ctrl+e` / `ctrl+k` |
| Fold every folder in the explorer | `ctrl+left` |
| Rename / delete (to the system trash) | `f2` / `delete` |

The explorer marks each file with a small coloured icon by type. The selected row is blue while the explorer has the keys and grey otherwise. `explorer_icons` in `settings.toml` changes the icons.

Closing a tab with unsaved changes asks Save, Discard or Cancel. Discard keeps a copy in the [recovery folder](troubleshooting.md#recovery). Explorer copy, move and rename never overwrite. A right click in the explorer opens a menu; folders also have **Search in Folder** and **Replace in Folder**.

## Pictures and video

Open an image from the explorer to see it in a tab: png, jpg, jpeg, gif (animated), webp, bmp, ico and svg.

- The window shows real pixels. `--tui` shows coarse colour blocks.
- With the picture focused: `+` / `-` zoom, `0` fits, `1` is 100 %, arrows move.
- The wheel zooms and a drag moves. Zoom goes from 10 % to 1600 %. Fit never enlarges a small picture.
- A picture tab never changes its file.
- Go to Line does not work over a picture.

A video (mp4, m4v, mov, webm, mkv, avi) shows its first frame, length and size.

- Press `enter`, or click the cover or the link, to open it in your computer's own player.
- vr-ide does not play video itself.
- The cover needs `ffmpeg`. It is optional and not part of the package.
- Without it, the tab shows the name, the size and the link.

An SVG opens as a picture.

- **Open as Text** shows its text: right-click it in the explorer, use the palette, or click the label on the info line.
- **Open as Picture** in the palette goes back. Save your changes first.
- A search result, or a terminal link with a line number, opens the text at that line.
- A `.svg` file you create in vr-ide opens as text.
- At the next start, a local file comes back the way you left it.

Over SSH:

- Images and videos up to 16 MiB open from the server. An SVG picture can be up to 8 MiB.
- A server video is copied to a private file on this computer. It is removed when vr-ide ends.

## Find and replace

`ctrl+f` opens the find box. Scope is **File** (default) or **Project**; press `ctrl+f` again to switch. `f4` / `shift+f4` jump between matches. More keys: [keymap.md](keymap.md#the-find-box).

| Query | Searches for |
|---|---|
| `foo` | the text `foo`, case-sensitive |
| `foo/i` | `foo`, ignoring case |
| `/fo+/` | the regular expression `fo+` |
| `/fo+/i` | the regular expression, ignoring case |
| `a\/b` | the text `a/b` |

In Project scope press `enter` to search. Files matched by `.gitignore` are skipped.

Replacing across files is previewed first:

1. Fill in both fields, then press `enter` in the replace field.
2. The box lists a preview per file. Nothing is written yet. `space` checks or unchecks a file.
3. Press `enter`, then choose Replace. `esc` closes the preview.

Open files change in their buffer as one undoable edit and are not saved for you.

## External changes

If an open file changes on disk:

- No unsaved changes: it reloads by itself.
- Unsaved changes: a prompt asks **Reload** (your text is copied to the recovery folder) or **Keep mine**.
- Saving over a changed file asks **Keep mine**, **Reload** or **Cancel**.

## Quit guard

`ctrl+q` quits at once when everything is saved. Otherwise one dialog lists unsaved files and running terminals, and offers Save all, Discard or Cancel.

## Terminal

``ctrl+` `` opens a terminal panel running your `$SHELL` in the project root. Press it again to hide the panel; shells keep running.

- A focused terminal gets every key. vr-ide keeps only ``ctrl+` ``, `F1`, `ctrl+f7` (panel position), `ctrl+f8` / `ctrl+f9` (size), `F11` (full screen), `ctrl+n` (new terminal), `ctrl+w` (close) and `ctrl+up` / `ctrl+down` (previous / next command).
- `+` after the tabs opens a terminal; `x` closes one. `f8` / `shift+f8` switch tabs. Drag a tab to reorder.
- `/term right` / `/term bottom` move the panel. `terminal_position = "right"` keeps it.
- `F11` gives the terminal the whole window; press it again to restore.
- In bash and zsh, a mark left of each prompt shows how the command ended: blue dot for success, red `×` for an error, a ring while it runs. Point at a mark to see when it ran, how long it took and its exit code.
- `ctrl+up` / `ctrl+down` scroll to the previous / next command. In a terminal without command marks (sh, fish, SSH) the keys go to the program.
- After a program exits: `Enter` restarts, `ctrl+w` closes.
- `shift+pageup` / `shift+pagedown` and the wheel scroll back (`scrollback`, 10 000 lines).
- Drag to select. The selection is copied when you let go, also for middle-click paste.
- The bottom row then says `Copied to clipboard` for a moment.
- Double click selects a word, triple click a line. The selection stays put while output scrolls.
- `ctrl+shift+c` copies, `ctrl+shift+v` pastes.
- In programs that use the mouse, a drag goes to the program. Hold `shift` to select instead.
- A program can copy to your clipboard with OSC 52, also over SSH. It can never read it. A text over 1 MiB is refused.
- A copy that fails shows a notice.
- In a plain terminal, ``ctrl+` `` arrives as `ctrl+space`. Set `terminal_pass_nul = true` if a program needs `ctrl+space`.

### Links in terminal tabs

`ctrl+click` opens the link under the pointer.

| What you click | What happens |
|---|---|
| An `http` / `https` URL | opens in the browser |
| An OSC 8 link (`http`, `https`, `file`) | first click shows the target, the next opens it |
| `path`, `path:line` or `path:line:col` | opens the file at that line |

In `ssh`, `mosh`, `docker` or `kubectl` sessions only URLs open.

## SSH connections in the explorer

The explorer's **SSH** section lists saved connections to Linux servers.

1. Click `+` and enter host, user, password or key file, and start folder.
2. Click the row to connect. The server's folder fills the explorer and a terminal opens.

Editing, search and git run on the server. vr-ide uses your system `ssh`, so `~/.ssh/config`, keys and known hosts apply. Passwords go in the system keyring. The row menu has New Terminal, Disconnect, Edit and Remove.

vr-ide installs one small helper in `~/.vr-ide-server` on the server. Remove it with **Remove…** or by deleting the folder. More: [remote.md](remote.md).

## Git

The gutter marks changed lines and the status bar shows the branch with `↑n ↓n`. `git_inline_blame = true` shows blame on the cursor line. `shift+f2` shows or hides a blame column. vr-ide only reads the repository; use a terminal to stage, commit, push or pull.

- `ctrl+shift+g` lists the changed files of every open folder in the side column. Press it again to go back.
- `enter` or a click on a file opens its diff in a tab: added lines green, removed lines red.
- `k` keeps a change: the file leaves the list until it changes again.
- `r` puts the file back to the last commit after you confirm. A file not in the last commit goes to the trash.
- Before a revert, your current text is saved as a recovery copy. The notice names it.
- Revert never touches the staging area: a staged change stays staged.

## Clipboard

Copy and paste use the system clipboard. Without a display (SSH, console), copying uses OSC 52 and goes to your local terminal's clipboard. Use your terminal's own paste for text from other programs.

## Window and terminal

vr-ide opens its own window (X11 or Wayland) when a display is available and `--tui` is not given. Otherwise it runs in the terminal. If the window cannot open, it says why and runs in the terminal.

- Closing the window is the same as `ctrl+q`.
- Started from a shell, the window keeps that shell busy; add `&` to get the prompt back.
- `super` (`cmd`) chords cannot be bound ([keymap.md](keymap.md)).
- Input methods (IBus, Fcitx) work, including Vietnamese.
- Set the font with `font_family`, `font_size` and `line_height` ([configuration.md](configuration.md#window-font)).
