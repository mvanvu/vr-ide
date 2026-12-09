# Keymap

vr-ide has its own key set (USER-5, keyset v2 D261): one key per command, and no default uses
`alt`. vr-ide's own window is the key reference: a default is any chord the window receives, so
the set includes `ctrl+shift+f`, `ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i`, which a terminal
without the kitty keyboard protocol cannot send (it sends `ctrl+i` as `tab`; see [Keys in the
window](#keys-in-the-window)). In `--tui` there, a startup notice lists those keys and the palette
(`f1`) runs their commands. All other defaults are `ctrl` with a letter, or an F key alone, with
`ctrl` or with `shift`. The exceptions are the built-in `space space` of read mode (below) and `ctrl+h`
(byte 0x08; GNOME Terminal's Backspace sends 0x7f, so the two stay apart). The list below comes from `crates/vr-config/defaults/keymap.toml` (keys) and
`crates/vr-ide/src/commands/registry.rs` (command names and titles). The palette (`f1`) lists
every command with its key.
Slash commands (type `/` in the palette) are listed in [commands.md](commands.md).

## Read mode and edit mode

A file opens in **read mode** (normal mode): everything that does not change the text works
(move, select, copy, find, save, go to line, palette); typing and every text-changing key or
command (enter, backspace, delete, paste, cut, undo, redo, indent, line operations, replace in the
file) does nothing and shows the hint "Read mode: ctrl+i to edit" (in `--tui` without the kitty protocol: "Read mode: f1 → Enter Edit Mode to edit"). A tab is back in read mode
whenever the editor gets the keys on it again (tab switch, back from the explorer or the find box, a
dialog, or a palette closed without running a command). The status bar shows `READ` or `EDIT`.
Project replace and reloads from disk still update open files in either mode.

| Mode | Key | Does |
|---|---|---|
| Read | `ctrl+i` | enter edit mode (a keymap binding, `editor.edit_mode`) |
| Read | `space` `space` | open Go to File (like `ctrl+p`) |
| Read | `space` + any other key | shows the hint "space space: go to file" and nothing else |
| Read | `tab` | focus the next part: editor → explorer → terminal → AI panel (each when shown) → editor; the find box is not in the cycle (`ctrl+f` reaches it, it keeps `tab` for its fields) |
| Edit | characters, `enter`, `backspace`, `delete` | edit the text |
| Edit | `tab` / `shift+tab` | indent / outdent |
| Edit | `esc` | back to read mode |

A single `space` in read mode waits for the second key. `space space` is built in, not a keymap
entry (a keymap binding is always one key). Without the kitty protocol a terminal sends `ctrl+i`
as `tab`, so `--tui` there enters edit mode from the palette (Enter Edit Mode). From the explorer `tab` also moves the focus on; a focused
terminal keeps `tab` for its program (``ctrl+` `` hides the panel; a click on the editor gives the
keys back with the panel shown).

## Default keys

### Global (any focus, unless the focused panel binds the same key)

| Command | Title | Key |
|---|---|---|
| `app.palette` | Command Palette | `f1` |
| `app.quit` | Quit | `ctrl+q` |
| `file.goto` | Go to File | `ctrl+p` (read mode: `space` `space` too) |
| `file.open` | Open File | `ctrl+o` |
| `file.save` | Save | `ctrl+s` |
| `file.save_as` | Save As | `ctrl+shift+s` |
| `file.close` | Close File | `ctrl+w` (closes the active file tab; a focused terminal closes itself instead, an AI session gets the key) |
| `explorer.new_file` | Explorer: New File | `ctrl+n` (creates the file on disk; there are no untitled buffers; in the active file's folder, else the explorer's selected folder, else the active workspace folder; in the explorer see below; a focused terminal opens a new terminal) |
| `tab.next` | Next Tab | `f9` |
| `tab.prev` | Previous Tab | `shift+f9` |
| `explorer.toggle_focus` | Explorer: Toggle and Focus | `ctrl+e` (hidden: shows the explorer and focuses it; shown: hides it and the editor gets the keys) |
| `explorer.focus` | Explorer: Focus | `ctrl+b` |
| `explorer.reveal` | Explorer: Reveal Active File | `ctrl+k` |
| `explorer.toggle_hidden` | Explorer: Toggle Hidden Files | `ctrl+h` |
| `explorer.toggle_ignored` | Explorer: Toggle Ignored Files | `ctrl+f6` |
| `search.workspace_folder` | Search in Workspace Folder | `ctrl+shift+f` (the find box in Project scope limited to the active workspace folder: the root of the active file, else of the explorer's selected row; every folder when neither is in one; with no folder open it says to add one) |
| `search.replace_workspace_folder` | Replace in Workspace Folder | `ctrl+shift+r` (the same with the replace row) |
| `terminal.toggle` | Terminal: Toggle Terminal | ``ctrl+` `` (see below) |
| `terminal.hide` | Terminal: Hide Terminal | `shift+f12` |
| `terminal.next` | Terminal: Focus Next Terminal | `f8` |
| `terminal.prev` | Terminal: Focus Previous Terminal | `shift+f8` |
| `terminal.grow` | Terminal: Increase Panel Size | `ctrl+f8` (height at the bottom, width on the right; the AI panel's width while it has the keys) |
| `terminal.shrink` | Terminal: Decrease Panel Size | `ctrl+f9` (height at the bottom, width on the right; the AI panel's width while it has the keys) |
| `terminal.toggle_position` | Terminal: Toggle Panel Position | `ctrl+f7` (bottom ↔ right for this session; `terminal_position` in settings keeps it) |
| `terminal.full_screen` | Terminal: Toggle Full Screen | `f11` (the active terminal tab, whatever runs in it, takes the whole window with one status row: its title and `f11 exit`; `f11` again gives back the layout of before; switching tabs keeps full screen, closing the last tab ends it; with no terminal tab a notice says so. Works from a focused terminal too. In `--tui`, when the host terminal keeps F11 for its own full screen, run it from `f1`) |
| `editor.toggle_blame` | Toggle Blame Annotations | `shift+f2` (blame column on / off for this session, every editor tab, read and edit mode; see `docs/commands.md`) |
| `terminal.new` | Terminal: New Terminal | `ctrl+n` in a focused terminal only (`[terminal]`; not in the palette) |
| `terminal.close` | Terminal: Close Terminal | `ctrl+w` in a focused terminal only (`[terminal]`; not in the palette; asks first while a program runs) |
| `focus.editor` | Focus Editor | `f3` (the editor gets the keys; the panels stay shown; not taken from a focused terminal: mc's F3) |
| `workspace.add_workspace` | Workspace: Add Workspace… | `shift+f1` (the in-IDE folder picker; the folder is added as one more workspace folder, like `/ws add`, with no question and nothing closed; the welcome screen's `+ Add workspace` button runs it too) |
| `remote.connect` | SSH: Connect to Host… | `ctrl+f1` (not in the palette, also `/remote`: opens `/remote `: recent remote workspaces and the `~/.ssh/config` hosts; the chosen host logs in in a terminal tab, then the server is added to this window as an SSH place with its folder; a host that is already connected says "already connected to <target>") |
| `ai.toggle` | AI: Show / Hide Panel | `f12` (hidden: shows the AI panel with the keys, on the session that needs you when one does; shown elsewhere: gives it the keys; focused: hides it, the agents keep running) |
| `ai.new` | AI: New Session… | `ctrl+f12` (the session picker in a new tab of the panel; with two or more local folders it asks which one after the tool) |
| `ai.next` | AI: Next Session | `f7` |
| `ai.prev` | AI: Previous Session | `shift+f7` |
| `ai.changes` | AI: Show Changes | `f6` (the list of files changed while the active session ran, at the top of its tab, with the keys; again, or `escape`: closes it) |
| `ai.keep` | AI: Keep Change | `f5` (only while the changes list has the keys or the editor shows a diff tab: drops the record, no question) |
| `ai.revert` | AI: Revert Change | `shift+f5` (same places: asks, then writes the earlier version back; a created file goes to the trash) |
| `ai.clear_context` | AI: Clear Context Now | `shift+f6` (also from a focused AI session: types `/clear` into the active claude session at its idle input box, then its hand-off line from `$VR_IDE_HANDOFF`, else a default line; refused while a team's workers run and in an SSH workspace; see "Clearing a session's context" in the README) |
| `ai.rename` | AI: Rename Session… | (palette; opens `/ai rename `) |
| `ai.close` | AI: Close Session | (palette, or the tab's `x`; asks "Close session?" first while the agent runs) |
| `ai.start_team` | AI: Start Team | (`/team [@account]`, not in the palette; claude with the ai-dev-team plugin, `--plugin-dir` on a verified snapshot and `/ai-dev-team:dev-team` as the first prompt of a new conversation) |
| `team.board` | Team: Show Board | (`/team board`, not in the palette; the read-only task board in the AI panel, local windows only; `esc` closes it) |
| `team.agent` | Team: Show Agent | (not in the palette; a worker's stream in the AI panel, local windows only; `esc` closes it) |
| `team.report` | Team: Run Report | (`/team report`, not in the palette; rebuilds `.ai-dev-team/workspace/run-report.md` from the board and vr-ide's run log and opens it; local windows only) |
| `team.monitor` | Team: Show Monitor | (`/team monitor`, not in the palette; the Monitor view in the AI panel, local windows only; `esc` closes it; see [team.md](team.md#the-team-monitor)) |
| `team.monitor_toggle` | Team: Monitor On/Off | (`/team monitor on` and `/team monitor off` set it explicitly, not in the palette; switches the team monitor of this folder, off by default; only the vr-ide that runs the team; local windows only) |
| `team.monitor_destination` | Team: Monitor Proposal Destination | (not in the palette; switches the selected text proposal between the plugin repository and a user-level override, same as `d` in the view; local windows only) |
| `ai.team_hangs_up` | AI: Hang Up (ai-dev-team) | (`/team hangs-up`, not in the palette; types `/ai-dev-team:hangs-up` and Enter into the active claude tab, nothing else; see [commands.md](commands.md#the-ai-dev-team-commands)) |
| `ai.team_iam_back` | AI: I'm Back (ai-dev-team) | (`/team iam-back`, not in the palette; types `/ai-dev-team:iam-back` and Enter into the active claude tab, nothing else) |
| `team.import_board` | Team: Import Board | `ctrl+f11` (not in the palette; imports the markdown boards of `.ai-dev-team/workspace/` into their JSON even while rows are in progress; only the vr-ide that runs the repo's team, a second one on the repo refuses; refused in an SSH workspace; works from the Team board view too, not from a focused AI session) |

On the right the panel takes the editor's full height under the tab bar and
`terminal_width_percent` (40 % by default, at least 20 columns) of the editor column; drag the
separator left of it to resize. While the editor column (the screen right of the explorer) is
under 60 columns wide the panel is shown at the bottom.

### `[editor]`

| Command | Title | Key |
|---|---|---|
| `editor.edit_mode` | Enter Edit Mode | `ctrl+i` (enters edit mode; `--tui` without the kitty protocol runs it from the palette) |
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
| `edit.outdent` | Outdent | `shift+tab` (`ctrl+[` is Escape for terminals) |
| `edit.toggle_comment` | Toggle Line Comment | `ctrl+/` |
| `editor.read_mode` | Enter Read Mode (also clears the selection) | `escape` (in the find box, palette, dialogs and panels `esc` keeps its own meaning) |
| `nav.goto_line` | Go to Line | `ctrl+g` |
| `find.open` | Find | `ctrl+f` (opens the find box on the file, on the project when no file is open; in the box it switches the scope File ↔ Project, see [The find box](#the-find-box)) |
| `find.next` | Find Next | `f4` (next match; in Project scope the next result) |
| `find.prev` | Find Previous | `shift+f4` (previous match or result) |
| `find.replace_open` | Replace | `ctrl+r` (the replace row of the box in its scope: File scope switches the tab to edit mode and `enter` in the replace field asks Replace: One / All / Cancel; Project scope, or no file open, is the project replace; it works in the box on the project too) |

### `[explorer]`

| Command | Title | Key |
|---|---|---|
| `explorer.rename` | Explorer: Rename | `f2` |
| `explorer.new` | Explorer: New File or Folder | `ctrl+n` (asks File / Folder, File first, then the name) |
| `explorer.delete` | Explorer: Delete | `delete` (asks first, then moves to the system trash) |
| `explorer.copy` | Explorer: Copy | `ctrl+c` |
| `explorer.cut` | Explorer: Cut | `ctrl+x` |
| `explorer.paste` | Explorer: Paste | `ctrl+v` |
| `explorer.search_folder` | Explorer: Search in Folder | `ctrl+shift+s` while the explorer has the keys (global: Save As), also the right-click menu of a folder or root row: the find box in Project scope limited to the folder under the cursor, a file row's own folder |
| `explorer.replace_folder` | Explorer: Replace in Folder | `ctrl+shift+r` while the explorer has the keys (global: Replace in Workspace Folder), same menu: as above with the replace row |
| `explorer.goto_file` | Explorer: Go to File in Folder | `space` `space` while the explorer has the keys (built in like the reading editor's, not a keymap binding; a single `space` does nothing): Go to File listing only the files under the folder under the cursor, a file row's own folder; in `--tui` without the kitty protocol use f1 (the palette lists all three) |

### `[ai]`

A focused AI session receives every key except eleven: `f1`, `f3` (`focus.editor`), `f6` (`ai.changes`), `f7` / `shift+f7`
(`ai.next` / `ai.prev`), `f12` (`ai.toggle`), `ctrl+f12` (`ai.new`), `shift+f6` (`ai.clear_context`), `ctrl+f8` / `ctrl+f9`
(`ai.grow` / `ai.shrink`: the panel's width) and ``ctrl+` `` (`terminal.toggle`; NUL follows the
`terminal_pass_nul` rule of terminals). `f5` / `shift+f5` and every `ctrl` letter reach the agent.
There is no `ctrl+n` / `ctrl+w` here (unlike `[terminal]`): agents' prompt editors use `ctrl+w`
(delete word) and other `ctrl` letters, so a session takes only F keys from the program. Add your
own keys to `[ai]` to take them from agents.

| Command | Title | Key |
|---|---|---|
| `ai.grow` | AI: Increase Panel Width | `ctrl+f8` |
| `ai.shrink` | AI: Decrease Panel Width | `ctrl+f9` |

The AI panel is a column right of the editor from the top row to the notices, one tab per agent
session (`n tool[@account][·k]`). Its width is `ai_width_percent` (40 % by default, at least 30
columns; the editor keeps 30) of the screen right of the explorer; drag its separator to resize.
Under 60 columns the shown panel takes that whole area until it hides. While it shows, a terminal
set to the right is drawn at the bottom of the editor column (`ctrl+f7` then says it goes to the
right when the AI panel hides).

### `[palette]`

No keymap entries; the palette's keys are built in (see below).

### `[terminal]`

A focused terminal receives every key except ten: ``ctrl+` ``, `f1` (the command window, from
the terminal too), `f12` / `ctrl+f12` (the AI panel), `ctrl+f7` (panel position, bottom ↔ right), `ctrl+f8` / `ctrl+f9` (grow /
shrink the panel), `f11` (`terminal.full_screen`: full screen on / off; programs no longer get `f11`), `ctrl+n` (`terminal.new`: a new terminal tab, as the `+` button does) and
`ctrl+w` (`terminal.close`: closes this terminal, as its `x` does; it asks "Close terminal?" first
while a program other than the shell runs). Other global keys such as `ctrl+s`, `ctrl+p` or `f8` go to the program.
Add your own keys to `[terminal]` to take them from programs.

| Panel | ``ctrl+` `` does (wherever the keys are) |
|---|---|
| hidden | shows the panel and focuses it (a terminal starts if none runs) |
| shown | hides the panel; a focused terminal gives the keys to the editor; the terminals keep running |

To leave a terminal with the panel shown, click the editor. The panel's tab bar has a `+` after the
tabs (a new terminal in the active file's workspace folder) and an `x` at the end of each tab
(closes that terminal, its programs are hung up; the last one hides the panel; while a program other than the shell runs in it, "Close terminal?" asks first, Cancel being the default); in a focused terminal
`ctrl+n` and `ctrl+w` do the same. `shift+f12` (from the editor, explorer or find box) hides the panel too.
Without the kitty protocol the terminal sends ``ctrl+` `` as NUL, the same byte as
`ctrl+space`; vr-ide takes NUL as ``ctrl+` `` too, inside a focused terminal as well, unless
`terminal_pass_nul = true` (then the program gets NUL and a click on the editor gives the keys
back):

| Terminal | ``ctrl+` `` in a focused terminal | `ctrl+space` in a focused terminal |
|---|---|---|
| kitty protocol | hides the panel | goes to the program |
| legacy (default) | arrives as NUL and hides the panel | sends the same NUL: hides the panel |
| legacy, `terminal_pass_nul = true` | arrives as NUL and goes to the program | goes to the program |

A `ctrl+space` binding you add to `[terminal]` wins over the NUL rule.

### Commands without a default key (palette only)

| Command | Title |
|---|---|
| `file.reload` | Reload File from Disk |
| `ide.reload` | IDE: Reload (also `/reload`: restart vr-ide on the same files, terminals and AI sessions) |
| `file.save_overwrite` | Save (overwrite) |
| `search.project` | Search in Project (the find box in Project scope; `ctrl+f` twice does the same) |
| `search.replace_project` | Replace in Project (every folder, with the replace row) |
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
| `ssh.connect` | SSH: Connect to Host (not in the palette, run it as `/ssh `: opens `/ssh `: open sessions, recent lines, `~/.ssh/config` hosts) |
| `workspace.remove_folder` | Workspace: Remove Folder (the root row under the explorer cursor, else `/ws remove `; also on a root row's right-click menu as "Remove Folder from Workspace"; files on disk are never touched) |
| `workspace.save_as` | Workspace: Save As… (opens `/ws save `) |
| `workspace.open` | Workspace: Open… (opens `/ws open `: a folder or a `.vr-workspace` file) |
| `workspace.open_recent` | Workspace: Open Recent (opens `/ws recent `; the welcome screen lists them too, a click opens one) |
| `team.answer` | Team: Answer Question (not in the palette; the open `ask_user` question of the AI team; `a` in the Team board does the same; the answer goes only to the session that asked) |
| `calendar.prev_month` | Calendar: Previous Month (the welcome calendar card; `‹` on its title row) |
| `calendar.next_month` | Calendar: Next Month (`›` on the card's title row) |
| `calendar.choose_month` | Calendar: Choose Month… (the month picker; a click on the card's month and year) |
| `calendar.today` | Calendar: Today (back to today's month and day) |

Match case and regex are part of the query (see [The find box](#the-find-box)); there are no
option commands. A new terminal starts in the active file's workspace folder (the first one still on disk
when that one is gone); there is no palette entry or slash command for it: the panel's `+`, or `ctrl+n` in a focused terminal.

## The find box

`ctrl+f` opens one box under the tab bar, with its results listed under it over the width of the
editor column. It has a scope, shown at its left: **File** (the default: the active file) or
**Project** (every workspace root). `ctrl+f` again while the box has the keys switches the scope;
the text goes along, and switching to Project with a query searches at once. With no file open the
box opens on the project.

| Query | Searches for |
|---|---|
| `foo` | the text `foo`, case-sensitive |
| `foo/i` | the text `foo`, ignoring case |
| `/fo+/` | the regular expression `fo+`, case-sensitive |
| `/fo+/i` | the regular expression `fo+`, ignoring case |
| `a\/b` | the text `a/b` (`\/` is a slash that is neither a regex delimiter nor the `/i` marker) |

A bad regular expression is shown in the box and nothing is searched. There is no whole-word
option (a regex `/\bfoo\b/` does it). A selection on one line becomes the query when the box opens
(slashes typed as `\/`, so it is searched literally).

**File scope** lists every match as `line  text` with the match highlighted, one row per match (a
line with two matches is listed twice), at most 20 000 (`20000+`). The list follows typing; the
editor shows the selected match and highlights the others while the box is open. **Project scope**
searches on `enter` and lists the results under the name of each file (and of each root when the
workspace has several roots), the status ("3 results in 2 files") on the box's first row.

The box keeps its first rows for the fields (before a terminal panel at the bottom takes its rows; beside a panel on the right the box sits over the editor: in a short
window the panel gets smaller, not the fields) and takes up to two fifths of the editor for the list
(at least 3 rows, fewer when there is less to list; a status or error note above the list comes on
top); the editor stays visible under it at every size.

## Built-in keys (not in the keymap file)

Typing and cursor movement are built in and not listed in `keymap.toml`.

| Where | Keys |
|---|---|
| Editor | Arrows move; `home`/`end` go to line start/end; `ctrl+home`/`ctrl+end` go to document start/end; `pageup`/`pagedown` move one screen; `ctrl+left`/`ctrl+right` move by word; hold `shift` with any of these to extend the selection; `enter`, `tab`, `backspace`, `delete` and characters edit the text in edit mode; read mode's `space` keys and `tab` are described above |
| Everywhere | `esc` dismisses the notice shown (when the palette or the find box is not focused; in the editor in edit mode `esc` first returns to read mode) |
| Tab bar (editor) | A left click switches to the tab; a double left click (two presses on the same tab within 400 ms) also runs `explorer.reveal` for its file: the explorer is shown if hidden, expanded to the file (in its own workspace folder), the file selected and the explorer focused; a file the tree hides keeps the usual notice. Tabs without a file (`/keys`) only switch |
| Explorer | `up`/`down`, `pageup`/`pagedown`, `home`/`end` move (with `shift`, extend the selection); `right` expands a folder or steps into it; `left` collapses or goes to the parent; `enter` opens the file or toggles the folder; `tab` focuses the next part; `esc` returns focus to the editor. The explorer swallows plain typing |
| Explorer menu | A right click on a row (or below the rows, for the project folder) opens a menu of the `[explorer]` actions with their keys; dimmed ones do not apply there. `up`/`down`, `home`/`end` move over the others; `enter` or a left click runs one; `esc` or a click outside closes it; any other key closes it and does its usual job |
| Palette | `up`/`down`, `pageup`/`pagedown` move; `enter` runs; `esc` closes |
| Welcome calendar | A click on `‹` / `›` of the card's title row shows the previous / next month, on the month and year opens the month picker (`‹` / `›` change its year, a click on a month shows it; `esc` or a click elsewhere on the welcome screen closes it, before `esc` dismisses a notice), on **Today** goes back, on a day shows its almanac. See [Calendar](commands.md#calendar) |
| Dialogs | `left`/`right`/`tab`/`shift+tab` choose a button; `enter` confirms; `esc` cancels. A held (repeating) `enter` never confirms |
| Find box, File scope | typing searches as you type; `up`/`down`/`pageup`/`pagedown` move in the list (the editor shows the match); `enter` in the find field goes to the match and gives the editor the keys in read mode (the box stays open: `f4`/`shift+f4` go on); `shift+enter` there selects the previous match and keeps the box (terminals with the kitty keyboard protocol; others send it as `enter`); in the replace field `enter` asks "Replace: One / All / Cancel" (One first; the box shows "enter replace"; each replacement is one undo step); `tab`/`shift+tab` switch field; `esc` closes the box and returns to read mode. A click on a row selects that match |
| Terminal | Every key goes to the program except ``ctrl+` ``, `f1`, `ctrl+f7`, `ctrl+f8`, `ctrl+f9`, `f11` (full screen), `ctrl+n` (new terminal), `ctrl+w` (close this terminal), `f12`, `ctrl+f12` and these: `shift+pageup`/`shift+pagedown` scroll back (main screen only; a key sent to the program or a paste returns to the bottom, new output keeps the view); `ctrl+shift+c` copies the selection (nothing selected: a notice, nothing is sent), `ctrl+shift+v` pastes the clipboard (bracketed when the program asked for it). After the program exits, `enter` starts a new shell in the tab (an SSH tab connects to the same target again) and `ctrl+w` closes it. Mouse: drag selects and copies (a click on one cell selects and copies nothing), the wheel scrolls back (programs that ask for the mouse get it; hold `shift` to select anyway), a click on a tab switches to it, dragging a tab along the bar moves it there (past the last tab shown, onto `+N`, it moves on one place per cell; at the bar's left edge, past the first tab shown, it moves toward the front the same way), on its `x` closes it (asks "Close terminal?" first while a program other than the shell runs in it; Cancel is the default), on the `+` opens a new terminal, dragging the rest of the tab bar (at the bottom) or the separator (on the right) resizes the panel. `ctrl+click` on a link opens it (a plain click selects or goes to the program as before, and no part of a link's click reaches the program): an `http`/`https` URL in the text (also wrapped over rows; trailing `.,;:)]'"` left out) or an OSC 8 hyperlink opens in the browser through `xdg-open` (no shell; other schemes do nothing), a file reference `path`, `path:line` or `path:line:col` or a `file://` hyperlink opens in the editor at that line when it is an existing file under the workspace folders or the terminal's folder (relative paths start in the current folder of the program holding the terminal: the shell, or the program it runs); a terminal running ssh (an SSH tab, or `ssh`, `mosh`, `docker`, `kubectl` typed in it) or on an SSH workspace opens URLs only; a link holding an invisible format character (bidi override, zero-width) does nothing. With `ctrl` held, the link under the pointer is underlined, and an OSC 8 link whose target differs from its text shows ` → <target>` on the grid's bottom row (top row when the link is on the bottom one) |
| AI changes list (`f6`) | `up`/`down` move; `enter` opens the selected file as a diff tab in the editor (the list keeps the keys), or hides the "may be incomplete" line; `f5` keeps and `shift+f5` reverts the selected file; `escape` or `f6` closes the list. Other keys do nothing (they are not typed into the agent). Mouse: a click on `±N` in the tab bar opens the list, a click on a row opens its diff, a click on the session below gives it the keys back. |
| AI session picker | `up`/`down` move over the starts (tool headers are skipped); `enter` starts the selected one, or, for a tool that can pick up an earlier conversation (`continue_args` / `resume_args` in `ai_tools`), shows New / Continue last / Choose earlier first (Choose earlier opens the tool's own list in the tab); `esc` steps back (the empty state: hides the panel). A click on a row starts it |
| AI folder step | After the tool, when the workspace does not have exactly one folder: `up`/`down` move over the workspace folders and `+ Add folder…`; `enter` or a click picks (a folder goes on to New / Continue last / Choose earlier for a tool that has them; `+ Add folder…` opens the folder picker); `esc` steps back. From `/ai <tool>` the folder starts a New session at once |
| AI tab menu | Opened by a right click on a session's tab: `up`/`down`/`home`/`end` move over the rows that can be chosen (usage lines and the current account cannot), `enter` or a left click chooses (another account, `Remove account…`, which lists only the accounts no session uses, `Rename…`, `Close`), `esc` or a click outside closes it; any other key closes it and does its usual job |
| Folder picker | A popup (Add workspace, `+ Add folder…`) that takes every key and click: `up`/`down`/`pageup`/`pagedown` and the wheel move; `enter` or a double click goes into the folder (or to the typed path); `backspace` on an empty input goes up; typing filters (a text with `/`, or `~`, is a path); `ctrl+o` or `[Open this folder]` (`[Add this folder]` when the pick is added) picks the folder shown (or the typed path); `ctrl+t` or `[ ] hidden` shows hidden folders; `esc` or `[Cancel]` cancels |
| AI session | Like a terminal: every key but the `[ai]` ones goes to the agent; `shift+pageup`/`shift+pagedown` scroll back; `ctrl+shift+c` copies the selection (nothing selected: a notice, nothing is sent), `ctrl+shift+v` pastes. After the agent exits, `enter` starts it again in the tab with its continue arguments. Mouse: as in a terminal (`ctrl+click` opens links; paths open when they are files under the session's folder); a click on a tab switches to it, on its `x` closes it, on the `+` opens the picker; dragging the separator resizes the panel |
| Find box, Project scope | `tab`/`shift+tab` switch field; `enter` in the search field searches, in the replace field shows the replace preview, on a result opens it (read mode; the box stays open), and on a shown preview confirms the replace; `down` moves into the results; `up`/`down`/`pageup`/`pagedown`/`home`/`end` move in the list; `space` checks or unchecks a replace preview row; `esc` closes a preview (cancels a running replace), otherwise closes the box and returns to read mode |

A user binding for a plain key in a context wins over that context's built-in key.

## Keys in the window

vr-ide opens its own window when a display is available (see the README, "Window and terminal");
`--tui` runs it in a terminal instead. In the window every chord the operating system delivers
reaches vr-ide, so the limits of legacy terminals described in this file (no `ctrl+shift` chords,
`ctrl+i` as `tab`, `shift+enter` as `enter`, `ctrl+[` as `esc`, the NUL rule for ``ctrl+` ``) do
not apply there, and vr-ide shows no "cannot send" notice for a key you bind. The default keys are
the same in both. `super` / `cmd` chords that reach the window are ignored: no binding can name
them, and they never type the plain key.

Keys the system or desktop keeps for itself never arrive, so do not bind them:

| System | Examples |
|---|---|
| GNOME / Linux desktops | `super` and `super+` chords, `alt+tab`, `ctrl+alt+arrows` (workspaces), `alt+f4` |
| macOS | `cmd+q`, `cmd+tab`, `cmd+space` |
| Windows | the `win` key, `alt+tab`, `ctrl+alt+del` |

Which chords a desktop takes depends on its settings; one that does not reach vr-ide can be freed
there or bound to another key here.

## Overriding keys

Create `~/.config/vr-ide/keymap.toml` (or `$VR_IDE_CONFIG_DIR/keymap.toml`). Only the keys you list
change; everything else keeps its default.

```toml
# Global key (works unless the focused panel binds the same key).
"f5" = "file.reload"
"ctrl+t" = "search.project"

# Remove a built-in binding: an empty command name.
"ctrl+q" = ""

# Context tables: editor | explorer | palette | terminal | ai.
[editor]
"ctrl+k" = "edit.delete_line"

[explorer]
"f5" = "explorer.reveal"
```

A line can also name its context inline at the top level:
`"f2" = { command = "explorer.rename", when = "explorer" }`.

Lookup order: the focused context's table first, then the global keys. The terminal context is the
exception: a focused terminal gets every key except the ones in `[terminal]`, and a focused AI
session every key except the ones in `[ai]`.

Key spelling:

- Modifiers `ctrl`, `shift`, `alt` in any order, case-insensitive, joined with `+` to one key.
- The key is a letter, digit or symbol (`"ctrl+/"`, `"ctrl+]"`), `f1`..`f24`, `enter`,
  `escape`, `tab`, `backspace`, `delete`, `insert`, `home`, `end`, `pageup`, `pagedown`, `up`,
  `down`, `left`, `right`, `space`, or `plus`.
- The plus key is spelled `plus`, because `+` separates the parts: `"ctrl+plus" = "..."`.
- With `ctrl` or `alt`, a symbol that needs `shift` on a US keyboard is named `shift` plus its base
  key: `ctrl+{` and `ctrl+shift+[` are the same binding, and it is shown as `ctrl+shift+[`
  (likewise `ctrl+?` is `ctrl+shift+/`, `alt+!` is `alt+shift+1`). The same name is used by the
  terminal and the window. Without `ctrl` or `alt` the typed character is unchanged.
- A binding is one key; a key with a space in it (`"ctrl+x s"`) is reported as an invalid key and
  skipped (read mode's `space space` is built in, not a binding).
- Quotes around a key are optional when it is a plain word (`f2 = "explorer.rename"`).

An unknown command name or an invalid key is reported in a startup notice; the rest of the file
still applies. Every default key works in the window. A terminal without the kitty protocol cannot
send `ctrl+shift+f`, `ctrl+shift+r`, `ctrl+shift+s` and `ctrl+i`; a key the keymap binds that such a
terminal cannot send (these four, or for example `ctrl+shift+p`) is listed in a startup notice
(unless the command has another key that works), and `f1` opens the palette.
