# Slash commands

(These run inside vr-ide, in the window or in the terminal. The launch flags are below.)

Open the command window with `F1` (anywhere) or `space` `space` (read mode), then type `/`.
The list shows the matching slash commands with their arguments and a short description.

- `Tab` completes the command name, then the argument: paths for `/save-as`, `/ws add`
  (folders), `/ws save` and `/ws open` (folders and `.vr-workspace` files), relative to the
  project folder (`~` is your home folder); the file arguments of `/run` (after the program);
  for `/ssh` the files of `-i`, `-F`, `-E`, `-S` and `-o IdentityFile=` (relative to the
  workspace folder of the active file, as ssh resolves them) and, in the destination position,
  the recent targets and the hosts of `~/.ssh/config`; the tool names of `/ai` (setting
  `ai_tools`) followed by its words `usage`, `autoswitch` and `rename`, and `on` / `off` after
  `/ai autoswitch`; the theme names, the workspace folders of
  `/ws remove`, the numbers of `/ws recent` and `/recent`, the values of `/indent` and `/eol`,
  `en` / `vi` and the language ids of `/lang`, and for `/set` the setting names (with their value now), then
  `true` / `false`, the theme names or `en` / `vi` (for `language`). Hidden files are offered only when what you typed starts
  with `.`; a folder is read up to 1000 entries and at most 100 are offered.
- One match is completed (a folder ends with `/`; a finished `/ssh`, `/run` or `/ai` word gets a
  space). Several: `Tab` fills in what they share and the input shows `tab: list (N)`; the next
  `Tab` (or the first, when nothing is shared) turns the list into the candidates with `i/N` beside
  the input. There `Tab` / `shift+tab` (or `up` / `down`) step through them, `Enter` takes the
  candidate without running it, `Esc` goes back to the text from before the list (a second `Esc`
  closes the window) and typing closes the list and edits. A row highlighted with `up` / `down`
  before `Tab` is taken as it is (not in `/ssh`, where `Tab` completes the word being typed).
- `Enter` runs the command. On a partial name it takes the highlighted command (a command that
  needs an argument is completed instead).
- A command that does not exist, or a missing or wrong argument, shows an error under the input
  and keeps the text for correction.
- `Esc` closes the window and returns to read (normal) mode.
- Without `/` the window is the command palette and lists the named commands as before.

`/run` only acts on your `Enter`. It types the text, then `Enter`, into a terminal of the
integrated panel: the panel's own shell reads it as if you had typed it (vr-ide adds no shell of
its own), so a missing program shows that shell's error. `/run` uses the active terminal when its
shell is waiting for a command; when there is none, its shell has exited or a program started from
it holds the terminal (an AI tool, an editor, a password prompt), it opens a new terminal tab and
runs the command there, with a notice. `/ai <tool>` always starts a new session in the AI panel,
never in a terminal; `/ai` alone opens the tool picker there, as `ctrl+f12` does. `/ai usage`
shows the active session's account with its 5-hour and weekly usage and their reset times (claude
only: another tool's session gets `codex does not report usage`; see the README's AI panel usage
section). `/ai autoswitch off` (or `on`) turns the automatic
account switch at a usage limit off for the active session; its tab shows `⊘` while it is off.

`/ws open <folder>` switches the window to that folder alone, `/ws open <file>.vr-workspace` to the
folders the file lists; any other file is refused. With terminals or AI sessions open (running or
exited), it asks first: "Switching workspace closes 2 terminals and 1 AI session." (Continue /
Cancel, Cancel is the default). Then unsaved files are asked about (Save all / Discard, which keeps
a copy in the recovery folder / Cancel). Nothing closes before the last answer, so Cancel at either
step leaves the workspace, the tabs, the terminals and the sessions as they were. On the switch
every tab, terminal and AI session closes (their programs are ended) and both panels hide; the
window title names the new workspace. `/ws recent <n>` and a recent workspace on the welcome screen
ask the same. Opening the folder that is already the workspace changes nothing and asks nothing.
The new workspace goes to the front of `/ws recent`.

`/ws save` without a name saves to the workspace's own file only when that file is still the
version the workspace was opened from or last saved to; an edit made since (by hand or by another
vr-ide window) is refused, never overwritten. `/q!` quits without asking about unsaved files (a
copy goes to the recovery folder); running terminals still ask first, and "Quit anyway" then still
discards.

`/reload` (palette: IDE: Reload) closes this vr-ide and starts the installed vr-ide again: after
`scripts/install.sh` it runs the new build. Nothing reloads or redraws by itself while vr-ide runs;
only this command restarts it. Before anything closes it checks that the binary starts and takes
this reload (it asks it with a hidden `--reload-probe`; if not, an error says why and vr-ide keeps
running), keeps unsaved changes in the recovery folder, and records the command running in each
local terminal (read from `/proc`): a command the shell started whose own input and output are
the terminal is recorded (`npm run dev`, `make`, `cargo watch` with their children), never a
pipeline, a redirect, a background job or an interactive shell.
The new vr-ide (a window started as the desktop launcher starts it, or the terminal UI in the same
terminal) reopens the folders, files, layout, terminals and AI sessions (each on its own
conversation), types each recorded command into its terminal (the folder it was typed in) and
says so: "Reloaded: 2 terminals re-ran their command; 1 command not run again (…)". A remote window comes
back as its session restore does: the workspace first in the recent remote list.
`/reload-file` (palette: Reload File from Disk) reads the active file from disk again.

`/theme` changes the theme for this session; set `theme` in `settings.toml` to keep it.
`/term right` and `/term bottom` move the terminal panel for this session, as `ctrl+f7`
(Terminal: Toggle Panel Position) does; set `terminal_position` in `settings.toml` to keep it.
On the right the panel takes `terminal_width_percent` of the editor column (drag the separator,
or `ctrl+f8` / `ctrl+f9`, to change it) and falls back to the bottom while the editor column is
under 60 columns wide. A new terminal and closing one: the `+` and the `x` of each tab in the
panel's tab bar, or `ctrl+n` / `ctrl+w` in a focused terminal (no slash command).

`/ssh` (also: `ssh` and a space, or SSH: Connect to Host in the command list) lists the open SSH
sessions, the recently used lines and the `Host` names of `~/.ssh/config`; type what you would
type after `ssh ` in a terminal (`-i credentials/key user@host`, `-p 2222 user@host`,
`-J jump host`; quotes and `\` work, no shell runs it) and press Enter on its row. Relative paths
resolve in the workspace folder of the active file; the window shows `runs: ssh …` with them
resolved. The session starts in a terminal tab and takes the whole window once the login
succeeded; see "SSH sessions" in the README.

`/remote` (also: `ctrl+f1`, SSH: Connect to Host… in the command list) opens a folder of an SSH
host as this window's workspace. The list shows the recent remote workspaces (`#1`, `#2`, …)
and the `Host` names of `~/.ssh/config`; a typed `user@host`, `host` or `user@host:port` is
checked first ("SSH: not a valid target"). ssh logs in in a terminal tab that asks its own
questions; a popup then shows the helper steps (`esc` cancels), and a folder picker lists the
server's folders, starting in its home folder (`ctrl+o` opens the folder shown, `esc` cancels;
a recent row opens its folders directly). Open tabs close after the usual unsaved question. The
window then works on the server until it closes; `remote.install_dir` and
`remote.helper_download` in settings.toml say where the helper goes and whether it may be
downloaded.

Git (read only): in a folder that is a git repository (or inside one) the gutter marks the lines
of the active file that differ from the git index, unsaved changes included: a bar for added and
changed lines, a low or high bar where lines were removed. The status bar shows the branch (or
`detached <sha>`), `↑n ↓n` against its upstream, and `parent repo: <folder>` when the repository
was found above the workspace folder (e.g. a dotfiles repo in your home folder). Each workspace
folder uses its own repository; a folder without git shows nothing. Set `git_inline_blame = true`
in `settings.toml` for a dim `Author, 3 days ago • subject` after the cursor line once the cursor
rests there (`You, uncommitted` for lines not committed yet); it hides while you type. It is off
by default.

Blame annotations (`shift+f2`, palette "Toggle Blame Annotations"): a column left of the line
numbers shows the author and the commit date (`YYYY-MM-DD`, UTC) on the first line of each run of
lines from one commit and a thin `┊` on the rest; lines not committed yet show `Not committed yet`.
It is on or off for the whole session and every editor tab, in read and edit mode, next to the
gutter marks and the inline blame. While you edit, each annotation stays on its line and new or
changed lines show as not committed; saving reads the blame from git again. The column needs room
beside the text: when the editor leaves fewer than 72 cells next to the line numbers (about 76
columns of editor with no side panel; open panels and a wider line-number gutter take more) the
author is shortened, below 50 cells the column hides.
A file outside a repository, an untracked file or one over the size cap shows a notice instead. Stage, commit, push, pull and
history are done with git in a terminal tab.

File commands act on the active tab. `/rename <name>` renames its file in the same folder with the
explorer's checks (one name, no `/`; an existing name is never replaced) and the tab follows,
unsaved changes included. `/copy-relpath` copies the path relative to the workspace folder that
holds the file. `/recent` lists the last 20 files opened in any vr-ide window (kept in
`~/.local/state/vr-ide/recent-files.toml`, written in the background); `/recent 3` opens the
third, `/recent main.rs` the newest whose path contains `main.rs`.

Text commands change the selected lines (`/sort`, `/unique`, `/trim`, `/indent`) or the selected
text (`/upper`, `/lower`), or the whole file when nothing is selected. Like typing they need edit
mode (`ctrl+i`; `--tui` without the kitty protocol: Enter Edit Mode from the palette); in read mode they show the read-mode hint and change nothing. Each one is a
single undo step. `/unique` keeps the first of equal lines; `/trim` drops trailing spaces and tabs.
`/indent 2|4|tab` re-indents: the old indent step is the most common indent increase between
lines of the whole file (blank lines and block-comment lines such as ` * text` are skipped; a
selection uses the step of the whole file too), each step becomes the new unit and columns left
over stay spaces; the file then indents with that unit. `/eol lf|crlf` converts every line break
and marks the file changed; in a file with no line break yet it sets the break that Enter and
paste insert. `/lang en` and `/lang vi` switch the interface language at once and write
`language = "en"` or `"vi"` into `settings.toml`, so the next start keeps it (text without a
Vietnamese translation yet shows in English); any other `/lang <id>` highlights the file as that
language until the tab closes.

`/set <name> <value>` changes one `settings.toml` setting for this session (the file is not
written); the value is checked as in the file (type, range, theme names). Only that setting is
applied: explorer toggles and the terminal height you changed stay as they are.
`/config` and `/keymap` open your `settings.toml` and `keymap.toml`; a missing one is first
made from the built-in defaults with every line commented out, so it changes nothing until you
uncomment a line. Saving either file, in vr-ide or in another editor, reads it again at once:
of `settings.toml` only the settings whose value in the file changed are applied (as `/set`
does, so a `/set` or a toggle of this session on another setting stays); `keymap.toml` replaces
the keys in use. A file with an error (bad TOML, an unknown name, a wrong value) changes
nothing: the old values stay and the error is shown. `/keys` shows the keys of the keymap in use in a read-only tab (keys a terminal without the kitty keyboard
protocol does not send are marked).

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
| `/ai [<tool> [@account]]` | Start an AI tool of ai_tools in the AI panel (none: pick one); /ai rename <name>, usage, autoswitch on/off |
| `/team [@account]` | Start the AI team: claude with the ai-dev-team plugin, in the workspace folder; /team report: the run report; /team update: download the newest ai-dev-team now |
| `/ssh [ssh args]` | Open an SSH session, args as after ssh (none: list hosts) |
| `/remote [host\|#n]` | Open a folder of an SSH host as this window's workspace (none: list hosts) |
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
| `/reload` | Restart vr-ide; files, terminals and AI sessions reopen, running commands run again |
| `/q` | Quit (asks about unsaved files) |
| `/q!` | Quit, discarding unsaved changes (copy kept in recovery) |
<!-- slash-commands:end -->

## Launch flags

```
vr-ide [--tui] [<dir>|<file>]...      open folders and files
vr-ide [--tui] <file>.vr-workspace    open a workspace file (alone)
vr-ide [--tui] --session              reopen the last session (what the menu entry runs)
vr-ide --install-desktop              add the app-menu entry (alone)
vr-ide --uninstall-desktop            remove it (alone)
```

- `--tui` runs the editor in the terminal. It can stand anywhere among the arguments of the editor
  forms above; it is not accepted with the two desktop flags.
- Without `--tui`, vr-ide opens its own window when the build has the `window` feature (the
  default) and a display is reachable: `WAYLAND_DISPLAY` or `DISPLAY` set and not empty on Linux.
  Otherwise (SSH, a console, a terminal-only build) it runs in the terminal. If the window cannot
  be opened, it prints the reason on stderr and runs in the terminal instead.
- The window does not need a terminal; the terminal mode needs an interactive one.

## Away mode

"AI: Away Mode" (`ai.away`, `ctrl+f10`) turns away mode on and off for this vr-ide (every window;
it is kept in the state folder as `ai-away` and survives a restart; an SSH workspace window keeps it
in its own memory only). Typing "treo máy" into an AI tab as the whole line turns it on; "ngưng
treo máy", "tôi quay lại" or "tôi ở máy" as the whole line turns it off (case, Vietnamese marks
and punctuation do not matter; a longer line such as "đừng treo máy" does nothing, and anything
else typed leaves it as it is). The status bar shows `AWAY` while it is on. vr-ide itself makes
sure no AI session waits on you:

- Every claude session started while away gets, in vr-ide's own `--settings` file (never your
  settings files), `permissions.defaultMode = "dontAsk"` (a call that is not pre-approved is
  denied instead of asked) and a PreToolUse hook, `vr-ide --ai-away-hook <state>/ai-away`, that
  denies `AskUserQuestion` and `ExitPlanMode` with "The user is away (away mode). Do not ask;
  decide yourself, record the choice, and list anything only the user can do in the return
  report." The hook reads the away state on each call, so it stops denying once you are back
  (a state file that is there but unreadable counts as away; a missing one as off).
  The settings files of running sessions are rewritten on every toggle; claude does not reload
  its `--settings` file, so running sessions rely on the hook's state check and the next point.
- vr-ide reads the screen of every running claude session. A permission prompt (a command, an
  edit, a new or overwritten file, a fetch, a connection outside the sandbox, an MCP tool or
  skill, a Skill, entering or leaving plan mode, Claude in Chrome: a `Yes…` / `Allow…` choice and
  a `No…` / `Deny…` one under its question or title) or a question ("Type something." among the
  choices) is answered with Esc (claude's "No"), never with a Yes; once it is gone
  vr-ide types a line telling the agent the user is away and to go on without that step and list
  it in its report, then Enter. At most one answer per session every 2 s; a prompt that stays after
  three Esc presses is left alone. One notice per away period says it happened. Dialogs whose Esc
  is no refusal (the folder trust dialog, where Esc exits claude) are left alone.
- The same settings carry a Stop hook, `vr-ide --ai-away-stop-hook <state>/ai-away`: when a turn
  ends with a question to you, the hook tells claude not to stop: go on with the work it was
  already given, deciding open points by the recorded rules and writing each decision down, or,
  when that work is finished, end with a short report and no question, starting nothing new.
  Only the reply's closing sentence counts: it ends with `?`, asks or waits with "should I / do
  you want / let me know / reply with / bạn muốn / chờ bạn / xác nhận giúp …" where that reads
  as a request to you (not in a negation such as "không cần chờ bạn" or a report such as "đã xác
  nhận", "I was not sure which one"), or the reply ends with numbered options to pick (not a list
  of what was done or picked). A session that keeps asking is let stop after 3 such blocks within
  10 minutes (one notice; never a loop). Sessions that started before away mode (no Stop hook)
  get the same line typed at their idle prompt, with the same cap; the cap counts per claude
  session, so a session that both reach still gets at most 3.
- AI sessions of an SSH workspace run on the server, where vr-ide's settings file and hook do not
  reach: they get the screen answers only, and a notice says so.

Away mode also turns on by itself when vr-ide got no key, paste or mouse input for
`ai_auto_away_minutes` (10 by default) while an AI session runs; the status bar then shows
`AWAY (auto)` and the next input in any window (an SSH workspace window too) turns it off. `ai_auto_away = false` in
`settings.toml` turns this off. Away mode you turned on yourself stays until you turn it off.

Turning away mode off restores the settings of every session and says how many prompts were
refused meanwhile (by every window), how many turns that ended with a question were sent on, and
how many were let through after the cap. A session started while away keeps `dontAsk` for its run,
so vr-ide restarts it on its conversation (by id) at its next idle point: quiet, its input box
empty, no dialog, no turn running, no account switch under way. The notice says how many will
restart.

### The ai-dev-team commands

The ai-dev-team plugin has two commands you type yourself: `/ai-dev-team:hangs-up` (it asks every
open point once, then never asks again until you return) and `/ai-dev-team:iam-back` (it ends that
and gives the return summary). vr-ide keeps them in step with away mode in its team sessions (the
tabs started by "AI: Start Team" or `/team`); an ordinary claude tab is never typed into:

- When away mode goes on (the command, a typed phrase or auto away), vr-ide types
  `/ai-dev-team:hangs-up` and Enter into every team session on this machine, once per away period,
  at the session's next idle prompt: quiet, its input box empty, no dialog, no turn running, no key
  of yours in that tab for the last 20 seconds (so nothing is mixed into what you type), and
  nothing else of vr-ide (an account switch, a context clear or its hand-off request, a restart, a
  refused prompt) under way. A session that starts while away is told too, and so is a session
  whose conversation changes while away (`/clear`, a new run): the new conversation is not in
  hang-up mode.
- When away mode goes off, vr-ide types `/ai-dev-team:iam-back` and Enter, under the same rules,
  only into the sessions that were told in that period. A hang-up still waiting when away goes off
  is dropped, and an iam-back still waiting when away comes back is dropped, so a session gets at
  most one hangs-up / iam-back pair per period however auto away goes on and off.
- Typing `/ai-dev-team:hangs-up` or `/hangs-up` as the whole line of an AI tab marks that tab as
  told and turns away mode on once the turn the line started is over (claude back at its input
  box with no dialog and no turn running, whatever its footer shows; from two minutes after the
  line on, the input box itself is not required), so the plugin's one round of questions reaches
  you without vr-ide refusing anything (auto away can still turn it on earlier). Typing
  `/ai-dev-team:iam-back` or `/iam-back` turns away mode off at once. The line still goes to
  claude, and vr-ide does not type the command into that tab again.
- Whether the plugin's own hang-up mode turns on is up to the model: the plugin switches it on only
  when the hand-off turn's final message opens with `✅`, which it writes only once nothing blocks.
  vr-ide's own away guarantees (the hook that denies questions, the screen answers, the end-of-turn
  check and its cap) do not depend on that.
- Sessions of an SSH workspace run on the server, which does not load vr-ide's copy: they are
  never typed into, and one notice per away period says so.

"AI: Update Team Plugin" (`ai.team_update`, also `/team update`) downloads the newest ai-dev-team
from `team.plugin_repo` now instead of at the next five-minute check, with the same rules as that
check (fast-forward only, time limits, one download at a time across vr-ide windows, the snapshot
verified before use), without blocking the editor. One notice gives the result:
`ai-dev-team: <old> → <new>`, `ai-dev-team: <commit> is the newest` or
`ai-dev-team: update failed (…)`. The next session starts on the new snapshot; a running team run
keeps the commit it started with. Pressing Enter in a team tab whose input box shows
`/ai-dev-team:update` or `/update` (and no dialog) runs this command instead (the plugin's own
update does not apply to vr-ide's copy): vr-ide clears the input line and does not send it to
claude. Not available in an SSH workspace.
