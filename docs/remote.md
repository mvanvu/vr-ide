# Remote workspace over SSH

A vr-ide window can add the folders of a remote Linux server next to its local folders and work
on them the way it works on a local folder: explorer, editing and saving, terminals, AI sessions,
project search, go to file and the git views all run on the server. The window stays yours and
local; each connected server is one more **place** in it (see
[One window, several places](#one-window-several-places)). vr-ide uses your system `ssh`
(OpenSSH), so your `~/.ssh/config`, keys, agent and known hosts apply as in a terminal. This page
is the full description; the short version is in the [README](../README.md#remote-workspace-over-ssh).

- [Requirements](#requirements)
- [One window, several places](#one-window-several-places)
- [Connecting](#connecting)
- [Working in an SSH place](#working-in-an-ssh-place)
- [Status and a dropped connection](#status-and-a-dropped-connection)
- [Disconnect and close](#disconnect-and-close)
- [Forget an SSH target](#forget-an-ssh-target)
- [Session restore](#session-restore)
- [Settings](#settings)
- [The helper: what is installed, built and downloaded](#the-helper)
- [Security notes](#security-notes)
- [Not available yet](#not-available-yet)
- [Releasing the helper (maintainers)](#releasing-the-helper-maintainers)

## Requirements

- On your machine: `ssh` (OpenSSH client) on `PATH`. For an app without a local helper file
  (see [The helper](#the-helper)) also `curl`.
- On the server: Linux on x86_64 or aarch64, a `sh`, a checksum tool (`sha256sum`, `shasum` or
  `openssl`), a home folder you can write and that allows running programs (not `noexec`). No
  root, no sudo, nothing to install by hand.
- Optional on the server: `git` (git views), `claude` and/or `codex` (AI sessions).

## One window, several places

A vr-ide window always keeps its own local workspace. Every server you connect to is added as a
**place** beside it: an explorer section titled `SSH: <target>` below the local folders, holding
the server's folders. One window can hold the local workspace and several servers at once. A
target that is already connected is refused ("already connected to <target>"); a place that
dropped, or was restored from the session, is filled again by connecting it.

- Everything open belongs to one place: a file, a terminal tab, an AI session, a search result,
  an explorer row. A command acts on the place of the thing it acts on (save, close, reload and
  paste use the file's or row's own place). When there is no such thing, it uses the active
  place: in the terminal panel the active tab's place, in the AI panel the active session's, in
  the explorer the cursor row's section, otherwise the active file's; with no file, the place
  used last (the local one at start).
- The same path in two places is two different things: two tabs, two sets of expanded folders
  and selections in the explorer, two recovery copies. A save goes to the place the tab came
  from, never to another place that has the same path.
- Copy, cut and paste between this computer and a server, or between two servers, are refused
  with a notice; paste into a folder of the same place.
- No server path is read or written on the local disk, and no local path on a server. Each place
  has its own file access and a path of one place cannot reach another; see
  [Security notes](#security-notes).
- Some features work on the local disk only. While an SSH place is the active one they say
  "<feature> is not available in an SSH workspace yet" (list in
  [Not available yet](#not-available-yet)); with the local place active they work as always.
  A plain `/ssh` tab runs `ssh` on this machine whichever place is active.
- The window title names the local workspace only. A server is shown by its explorer section,
  its tabs and the status row.

## Connecting

Three ways, in any window (with or without a folder):

- `ctrl+f1`, (command `remote.connect`, not listed in the command palette);
- `/remote` in the command window, `/remote <host>` to name the host, `/remote #1` for the first
  recent remote workspace;
- the **SSH: Connect to Host…** entry on the welcome screen (shown when no folder is open).

Steps:

1. **Host list.** It shows the recent remote workspaces (`#1`, `#2`, …, newest first) and the
   `Host` names of `~/.ssh/config`. Typing filters the list; a typed `host`, `user@host` or
   `user@host:port` names a new host. A target that does not parse shows "SSH: not a valid
   target". Free ssh options are not accepted here (they stay with plain `/ssh` tabs). With no
   hosts configured the list says "no hosts in ~/.ssh/config; type user@host".
2. **Login tab.** A terminal tab "SSH login: host" opens and runs ssh. ssh asks every question
   itself there (host key, password, passphrase, 2FA). vr-ide never reads, stores or logs what you
   type. Cancelling (`ctrl+c`, closing the tab) or a failed login leaves the window unchanged and
   shows one notice. After a successful login the tab is hidden and kept alive: vr-ide owns one
   ssh connection per place (an OpenSSH ControlMaster) and the rest of the connect needs no
   second login. If your ssh config sets its own `ControlPath`, that one is used and vr-ide
   never closes it.
3. **Helper steps.** A popup shows "Checking the server", "Downloading the helper (n %)" (only
   for an app without a local helper file, once per version), "Copying the helper (n %)"
   (skipped when the same version is installed and its checksum matches) and "Starting". `esc`
   cancels and leaves nothing half-installed. A failure shows a message and **Details** (`enter`)
   with a sanitized tail.
4. **Server folder picker.** The title is "Open Folder on <target>". It opens in the server's
   home folder and lists the server's folders: `up`/`down` move, `enter` goes into a folder,
   `backspace` on an empty input goes up, typing filters (text with `/` or `~` is a path),
   `ctrl+t` shows hidden folders, `ctrl+o` (or **[Open this folder]**) picks the folder shown,
   `esc` cancels. A recent-workspace row skips the picker and opens its folders.
5. **The server is added.** The window gains the section `SSH: <target>` with the folder you
   picked, a terminal tab `SSH: <host>` on the server in that folder (it becomes the active
   tab), and a row in the recent remote list. The explorer shows that section at once: it opens
   if it was hidden and scrolls to the section, below however many local rows there are, with
   the cursor on its header (the keys stay with the new tab). Nothing local is closed and no
   question about local files or terminals is asked. Connecting as root asks once more
   ("Connect as root?").

If your ssh config forwards the agent to the server, vr-ide says so in one notice. Only one
connection can be set up per window at a time ("a connection is already being set up in this
window"); connect to the next host when it is done.

### Add and open folders

While an SSH place is the active one, `workspace.add_folder`, `workspace.open` and the AI
picker's **+ Add folder…** open the same server folder picker ("Add Folder on <target>" or
"Open Folder on <target>"). The pick is added to that server's section (a folder nested in, or holding, one of its folders
is refused with one notice) or, for open, becomes that section's only folder.
`/ws remove` names a folder of the active place; a folder of another place's section is refused
with one notice. Opening a local folder or a local workspace file is refused while an SSH place
is active; make the local place active first.

## Working in an SSH place

- **Explorer.** List, expand, new file/folder, rename, copy/cut/paste/move and delete all happen
  on the server for the rows of its section. Delete is permanent and asks "Delete permanently on
  host?" first (there is no trash on the server). A change made on the server by another program
  shows in the tree within a couple of seconds. A symlink is shown as a link; the tree does not
  follow it. One folder listing holds at most 100,000 entries. The section header has an x
  (disconnect) and a right-click menu with **Forget SSH Target…**.
- **Files.** Open, edit, save, save as and reload work with the usual changed-on-disk rules. A
  save is a compare-and-swap on the server: it writes a temporary file and renames it, keeps the
  file's mode (setuid/setgid dropped) and, if another program changed the file, asks before
  replacing only the version you were shown. Binary and non-UTF-8 files open read-only; files over
  16 MiB, FIFOs and devices are refused with a message.
- **Terminals and `/run`.** A terminal started while an SSH place is active (or from its section)
  runs on the server, in that place's folder, with your login shell there. One started in the
  local place runs here. Closing a tab ends that program's process group on the server.
- **AI sessions.** `claude` and `codex` run on the server, in a server terminal tab. The tool is
  found on the server with `which` over the absolute entries of its `PATH`; a tool that is not
  installed gives one notice naming the tool and the host, and the picker lists only what the
  server has. No local account, credential, account folder, path or API-key variable is sent and
  none is read: the tool uses the server's own login. Only plain locale and colour variables
  cross the wire. Other AI tools do not run on a server.
- **Search and go to file.** Project search runs in the place that was active when it started
  and streams its hits (a new query or `esc` cancels the old one); each result opens in its own
  place. Go to file lists that place's files. Path completion of typed paths reads the active
  place.
- **Git.** Branch, ahead/behind, the gutter and blame come from the server's `git`. Without `git`
  on the server one notice says so and everything else keeps working.

## Status and a dropped connection

The status row shows the state of the **active** place when it is an SSH place: `SSH: host`
(`SSH: root@host` for root). With the local place active it shows nothing about SSH. Each place
has its own link, so a drop affects only that place's tabs and section; the local workspace and
the other servers keep working. The states:

| Status | Meaning |
|---|---|
| `SSH: host` | connected |
| `SSH: host — not responding` | no sign of the server for 15 s |
| `SSH: host — disconnected, reconnecting (n)` | the link dropped; vr-ide retries |
| `SSH: host — login needed` | ssh needs a new login before it can reconnect |
| `SSH: host — failed` | the tries are used up, or the failure cannot be retried |
| `SSH: host — closed` | the place was closed |

When the link drops, tabs and unsaved text stay and can be edited; a save says it was not
written and the tab stays modified. Terminal and AI tabs keep their last screen with "ended:
connection lost — Enter to restart" (Enter before the link is back says "not connected"; press it
again once the link is back). vr-ide reconnects on its own with waits of 1, 2, 4, 8, 16, 30, 60,
60, 60, 60 seconds (10 tries). If ssh needs a new login, the login tab opens once. After the last
try the status says "failed"; **SSH: Retry Connection** (`remote.retry`, not in the command palette; Enter on the section header does the same) runs one more cycle for the active SSH place, or the window's only one. With several places and
none active, a notice asks you to focus a file, terminal or section of the one you mean. A
section that shows "disconnected" ("Enter reconnects") is connected again with Enter on its
header.

When the connection is back, every open file of that place is re-checked: unmodified files that
changed are reloaded, modified ones are flagged `[changed on server]` or `[deleted on server]`
(the save question follows), and one notice lists them. Explorer and git refresh. Enter in an
ended terminal tab starts a new login shell in the same folder; in an ended AI tab the same tool
starts again with its continue arguments. A save whose reply was lost in the drop is written
exactly once.

Terminals and agents do not survive a drop: the helper ends their processes 60 seconds after it
sees the drop (stdin closed, or 30 s without a frame), so nothing of the window stays on the
server.

The reconnect stops and sends nothing when it reaches another server than the first connect
(install id or user id differs) or when a workspace folder is now a different directory. A
dialog explains it ("Not the Same Server", "Not the Same Folder"); your tabs and unsaved text stay
and **Disconnect** closes that SSH place.

## Disconnect and close

An SSH place is closed by `remote.disconnect` (**SSH: Disconnect**, for the active SSH place or
the window's only one), the x of its section header, or closing its `SSH: <host>` tab. One
question names what of that place would be lost, for example "2 remote terminals, 1 agent" and
unsaved files ("Discard keeps a copy in the recovery folder"); with nothing to lose nothing is
asked. After you confirm, that place's files, terminals and AI sessions close, its server
processes end, its helper exits, the ssh connection vr-ide made for it is closed (`ssh -O exit`,
its control socket is removed), its login ssh ends and its section goes. The local workspace and
every other server are untouched. A connection on your own `ControlPath` is never closed with
`-O exit`; only vr-ide's own login process ends. Closing the window ends every place the same
way, with one question that counts all of them. A project replace in progress must end first.

## Forget an SSH target

**SSH: Forget Target…** (`remote.forget`, not in the command palette: use the right-click menu of an
`SSH: <target>` section header) removes everything vr-ide keeps for that target, so the IDE no
longer offers it. One question names what goes, with **Cancel** selected:

- the SSH place and its section; a connected place is disconnected first, and its terminals, AI
  sessions and open files close (unsaved changes are not kept, the question names them);
- its entry in the saved session (written at once) and its rows in `remote-recent` and
  `ssh-recent`;
- the recovery copies of its unsaved server files that the question lists (count and names).
  The saved session keeps the server's host name and helper install id once the place has
  connected, so the copies are found even before it connects again. An entry saved before vr-ide
  kept them has neither: the question and a notice then say its copies cannot be matched and are
  kept; connect to it, then Forget it again to delete them;
- its control socket folder under `<state>/cm/` (vr-ide's own master only);
- when it is connected, the helper vr-ide installed on the server, removed over the existing
  connection after the helper ended and before the connection closes: in each version folder of
  `remote.install_dir` (named `<version>-<12 hex digits>`) the `vr-server` file, its `log` and
  rotated `log.*`, then the version folder if it is empty. The server's `install-id` file (its
  identity marker, not a credential) and the temp file of an upload in progress stay, so other
  vr-ide windows or machines on that account still recognise the server; the install folder goes
  only when nothing else is left in it. When a `vr-server` still runs there (another vr-ide, or
  this place's helper still shutting down; looked for three times, a second apart), nothing is
  removed and a notice says it was left in place. An install folder that is unsafe (a link, not
  yours, writable by group or others, or under a home folder others can write) is refused and
  nothing is removed; when a file cannot be removed, a notice says the helper stays. When the
  place is not connected, a notice says the helper stays on the server.

vr-ide never touches `~/.ssh` (keys, `known_hosts`, `config`) or your own ControlPath master, and
keeps no passwords; the question says so. Another SSH place on the same server (the same helper)
keeps that server's helper and recovery copies, and other places and windows are untouched.
Connecting again later is a new connect: a typed target or a `Host` of `~/.ssh/config`.

### A saved target without a section

`/remote forget [host]`, typed in the command window, reaches a target that has no section in
the window, for example one you connected to with `/remote` or `/ssh` earlier. With no word the list shows every target that
`remote-recent` and `ssh-recent` save, once (`ssh://bob@H`, `-l bob h` and `bob@h` are one
target), and says how many entries of each list it has. Enter asks one question with **Cancel**
selected that names this window's entries of that target; **Forget** removes every entry of that
target from this window's lists and from both files, also one another window wrote since this
window read them (each file rewritten atomically, only when it held one). Nothing else changes:
`~/.ssh`, recovery copies and the helper on a server stay. A typed target goes through the same
target check as `/remote` ("SSH: not a valid target"). Typed text that is no saved target is the
first row ("nothing is saved for it", or not a valid target), so Enter says so and asks nothing;
saved targets that only contain the text (`web10` for `web1`) stay below it, reached with Down. A
target that has an open section in the window gets the full question above instead. The lists of
another vr-ide window are its own and are read again from the files when it next records a
target.

In the `/remote` list, a typed start of `forget` (`/remote fo`) lists the word `forget` first, so
Enter puts `/remote forget ` in the input; when the typed text is itself a host of `~/.ssh/config`
or of a recent remote workspace, that host stays first and the word comes last. A host literally
named `forget` is listed as `ssh://forget` and opens with Enter; typed, it is `/remote ssh://forget`.

## Session restore

`vr-ide --session` brings back each SSH place of the window as a **disconnected** section
`SSH: <target>` with its saved server folders, and starts nothing: no ssh, no login, no terminal.
Press Enter on the section header to connect; the usual login tab opens, the saved folders open
once it succeeds, then the `SSH: <host>` tab. vr-ide never connects on its own at start. A saved
folder that no longer exists on the server shows as `name (missing)` and is never created; the
others open (all missing: the server tab starts in the server's home folder).

The session file keeps one `[[ssh]]` entry per SSH place (at most 8):

```toml
[[ssh]]
target = "bob@devbox"
folders = ["/home/bob/p"]
expanded = ["/home/bob/p/src"]
```

Server paths live only in these entries, never as a local folder, tab, terminal folder, AI
session, recent file or recent workspace; server file tabs and server terminals are not kept. A
session written by an older vr-ide with a `[remote]` section is read once as one such entry and
that section is not written again. The recent remote list for the host picker is a separate file,
`remote-recent` in the vr-ide state folder (a 0600 file, newest first, at most 20 entries).
Unsaved text of a server file is kept in the recovery folder under a name that marks the host.

## Settings

In `~/.config/vr-ide/settings.toml`, table `[remote]` (a change applies to the next connect):

```toml
[remote]
install_dir = "~/.vr-ide-server"   # where the helper goes on the server
helper_download = true              # may an app without a local helper download it?
```

- `remote.install_dir`: `~/<folder>` or an absolute path made of letters, digits and `. _ / -`,
  not `.`/`..` parts, and not in or below `/tmp`, `/var/tmp`, `/dev/shm` or `/run/user`. A bad
  value refuses to connect and starts nothing; there is no fallback folder. Use it when the home
  folder is `noexec` or read-only.
- `remote.helper_download`: when `false`, vr-ide never downloads the helper; with no local helper
  file the connect fails with a message that says how to get it.

## The helper

vr-ide talks to the server through one small static program, `vr-server` (the helper), started
over your ssh connection. It is the only thing installed on the server:

- `~/.vr-ide-server/<version id>/vr-server` and a small
  `install-id` file there. The folder is `remote.install_dir`.
- Nothing else: no service, no cron entry, no shell profile edit, no listening socket, nothing in
  `/tmp`, no sudo.
- It runs only while you are connected: it ends when the connection ends.
- To remove it, use **Forget SSH Target…** or delete the folder (`rm -r ~/.vr-ide-server`). The
  next connect installs it again.

The connect copies the helper only when the same version is not installed there or its checksum
does not match; the sha256 of the file on the server must equal the hash compiled into vr-ide.
The server must not allow others to replace it: the folder (and every parent up to `$HOME`) must
be yours, not a link and not writable by group or others, or nothing is run.

### Where vr-ide gets the helper

In this order, using the first file whose size and sha256 match the values built into the app:

1. `<prefix>/share/vr-ide/server/<triple>/vr-server` next to the installed app
   (the package and `scripts/install.sh` put it there), or `server/<triple>/` beside the
   executable;
2. in a debug build, `dist/server/<triple>/vr-server` of the source tree;
3. the download cache `$XDG_CACHE_HOME/vr-ide/server/…` (default `~/.cache`);
4. a download (release builds only, and only when `remote.helper_download` is on).

A helper file beside the app that does not match refuses before anything is uploaded. Users never
need zig.

### Building it

`scripts/build-server.sh` builds static musl helpers for x86_64 and aarch64 into
`dist/server/<triple>/vr-server` and writes `dist/server/manifest.toml` (sha256 and size); the
app built afterwards carries those hashes. It needs `zig` and `cargo-zigbuild`. `--check` verifies
`dist/` against the manifests without building, `--check-binary <file>` refuses a file that is not
a static, stripped ELF. `scripts/install.sh` does not build by default: it installs the prebuilt
release helpers of its version (read out of the release `.deb`, checked against the release's
`SHA256SUMS`, else the release files `vr-server-<triple>`), each kept only when its size and
sha256 equal the pins in
`crates/vr-remote/server-release.toml`, and builds only with `--build-helpers`, or, with zig and
`cargo-zigbuild` on `PATH` (maintainers), when the version has no published helpers or when
`git diff v<version>` over vr-server and the workspace crates it uses (derived from the
`Cargo.toml` files, their `tests/`, `benches/` and `examples/` excluded), `Cargo.lock`,
`Cargo.toml` and `rust-toolchain.toml` shows changes (or cannot be run).
Without zig in that case it warns that the release helper may be older than the app.

### Downloading it

An app that carries release hashes and has no local helper file (for example one installed with
`cargo install`) downloads the helper of its own version once, on first connect, from
`https://github.com/mvanvu/vr-ide/releases/download/v<version>/vr-server-<triple>` using
`curl` (HTTPS only, at most 5 redirects, TLS 1.2 or newer, a size cap and a time limit). The
progress popup shows "Downloading the helper (n %)". The file is kept in the download cache only if
its size and sha256 equal the compiled values; anything else is deleted and never uploaded. This
download is the only network access of vr-ide itself. Without curl, or with downloads off or
failing, the message names the ways to get the helper: install curl, enable
`remote.helper_download`, or run `scripts/build-server.sh`.

## Security notes

- **Places, not a fence.** Every path carries its place and only the file access of that place
  accepts it: a server path cannot be handed to the local disk, nor the other way round, even
  when the same path exists in both. The document code refuses to touch a server file on this
  disk, so a save of a server buffer cannot land locally. Remote-capable commands act on the
  place of their object; local-only ones refuse while an SSH place is active. A source scan
  requires every local file call to be marked as local, and guard tests run every command and
  slash command in a window with a local folder and servers (with decoys of the same path in the
  other place) and check that nothing leaked either way. The source scan, the mismatch trap
  (which stops a path handed to the wrong place) and the sweep run in tests only; in the running
  app the typed place APIs are what stop a wrong path. The earlier process-wide "fence" no
  longer exists.
- **Refuses elevated starts.** The helper never runs with raised privileges (real and effective
  ids must match). It refuses to run as root (uid 0) unless vr-ide started it after your explicit
  "Connect as root?" confirmation.
- **What the helper can do.** Everything it does is done as your server user: it lists, reads
  and writes files under the workspace folders you opened, runs terminals and `claude`/`codex` in
  PTYs, searches, watches folders and runs `git`. It refuses paths outside those folders. It has
  no listening socket and talks only over the ssh connection that started it. Bad data from the
  server side (oversized frames, unknown frame kinds, paths outside the workspace) ends the
  connection with one notice; file content, passwords and command lines never appear in notices or
  logs.
- **Your ssh.** vr-ide never reads, stores or logs login input. No credential leaves your machine
  except through ssh itself. vr-ide never touches `~/.ssh`, also not when you forget a target.
- **Local state.** No server path is stored as a local workspace path (see
  [Session restore](#session-restore)). Each place has its own ssh connection; closing one never
  closes another's, and your own `ControlPath` master is never closed by vr-ide.
- **Names on screen.** A section header shows only the validated target, never text the server
  sent.

## Not available yet

While an SSH place is the active one these say "<feature> is not available in an SSH workspace
yet" (or the feature's own note); with the local place active they work as always:

- replace in files and replace in a folder;
- AI changes review, AI accounts, usage, limits and switching, and AI session history; clearing
  an AI session's context;
- opening local folders, local workspace files, local recent files or recent workspaces, saving a
  workspace file;
- editing `settings.toml` and `keymap.toml`, and the key table;
- reattaching a terminal or agent after a drop (they restart instead);
- copying or moving between places;
- trash on the server, automatic connect at `--session` start, a command-line `--ssh` option,
  macOS or BSD servers, port forwarding.

## Releasing the helper (maintainers)

The helpers are released with the app, by the release workflow
(`.github/workflows/release.yml`); the steps, approvals and re-runs are in
[packaging/get/RELEASING.md](../packaging/get/RELEASING.md). In short:

1. Bump the workspace version, merge to `master`, tag that commit `v<version>` and push the tag.
   Do not edit `crates/vr-remote/server-release.toml` by hand.
2. The `build` job runs `scripts/build-server.sh --release`: both helpers, packaged in the .deb,
   and this version's `server-release.toml` (version, sha256 and size per triple) in the runner's
   checkout, so the packaged app carries exactly these hashes.
3. The `publish` job uploads the helpers as release assets `vr-server-x86_64-unknown-linux-musl`
   and `vr-server-aarch64-unknown-linux-musl` (no checksum file: the app keeps a downloaded
   helper only when its size and sha256 equal the compiled values).
4. The `record-manifest` job checks the manifest against the published assets and commits only
   `crates/vr-remote/server-release.toml` to `master` (D229). From then on a from-source build of
   that version carries the release hashes and downloads the helper of its own version from the
   release when none is installed beside it.

The version in the manifest must equal the workspace version; `scripts/build-server.sh --check`
reports a mismatch. A local `scripts/build-server.sh` build whose helpers equal the recorded
release compiles as the release manifest (`server-release.toml`) instead of the dev one.
