# Remote workspace over SSH

A vr-ide window can work on a folder of a remote Linux server, the way a local window works on a
local folder: explorer, editing and saving, terminals, AI sessions, project search, go to file
and the git views all run on the server. vr-ide uses your system `ssh` (OpenSSH), so your
`~/.ssh/config`, keys, agent and known hosts apply as in a terminal. This page is the full
description; the short version is in the [README](../README.md#remote-workspace-over-ssh).

- [Requirements](#requirements)
- [Connecting](#connecting)
- [Working in a remote window](#working-in-a-remote-window)
- [Status, title and a dropped connection](#status-title-and-a-dropped-connection)
- [Disconnect and close](#disconnect-and-close)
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

## Connecting

Three ways in a local window (also one with no folder):

- `ctrl+f1`, or **SSH: Connect to Host…** in the command list (`F1`) (command `remote.connect`);
- `/remote` in the command window, `/remote <host>` to name the host, `/remote #1` for the first
  recent remote workspace;
- the **SSH: Connect to Host…** entry on the welcome screen (shown when no folder is open; it
  is not shown in a remote window).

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
   ssh connection per remote window (an OpenSSH ControlMaster) and the rest of the connect needs
   no second login. If your ssh config sets its own `ControlPath`, that one is used and vr-ide
   never closes it.
3. **Helper steps.** A popup shows "Checking the server", "Downloading the helper (n %)" (only
   for an app without a local helper file, once per version), "Copying the helper (n %)"
   (skipped when the same version is installed and its checksum matches) and "Starting". `esc`
   cancels and leaves nothing half-installed. A failure shows a message and **Details** (`enter`)
   with a sanitized tail.
4. **Server folder picker.** The title is "Open Folder on host". It opens in the server's home
   folder and lists the server's folders: `up`/`down` move, `enter` goes into a folder,
   `backspace` on an empty input goes up, typing filters (text with `/` or `~` is a path),
   `ctrl+t` shows hidden folders, `ctrl+o` (or **[Open this folder]**) picks the folder shown,
   `esc` cancels. A recent-workspace row skips the picker and opens its folders.
5. **The window becomes remote.** If the local window has unsaved files or running terminals, the
   usual question comes first; open local tabs close after it. Connecting as root asks once more
   ("Connect as root?").

If your ssh config forwards the agent to the server, vr-ide says so in one notice. Only one
connection can be set up per window at a time, and a window is one place: a remote window
refuses `remote.connect` ("already connected… open a new vr-ide window for another host").

### Add and open folders

In a remote window `workspace.add_folder`, `/ws add`, `/ws open` and the AI picker's
**+ Add folder…** open the same server folder picker ("Add Folder on host") and add a folder of
the same server, with the usual nested-folder question on server paths. Opening a local folder
or a local workspace file is refused in a remote window.

## Working in a remote window

- **Explorer.** List, expand, new file/folder, rename, copy/cut/paste/move and delete all happen
  on the server. Delete is permanent and asks "Delete permanently on host?" first (there is no
  trash on the server). A change made on the server by another program shows in the tree within
  a couple of seconds. A symlink is shown as a link; the tree does not follow it. One folder listing
  holds at most 100,000 entries.
- **Files.** Open, edit, save, save as and reload work with the usual changed-on-disk rules. A
  save is a compare-and-swap on the server: it writes a temporary file and renames it, keeps the
  file's mode (setuid/setgid dropped) and, if another program changed the file, asks before
  replacing only the version you were shown. Binary and non-UTF-8 files open read-only; files over
  16 MiB, FIFOs and devices are refused with a message.
- **Terminals and `/run`.** They run on the server in the workspace folder with your login shell
  there. Closing a tab ends that program's process group on the server.
- **AI sessions.** `claude` and `codex` run on the server, in a server terminal tab. The tool is
  found on the server with `which` over the absolute entries of its `PATH`; a tool that is not
  installed gives one notice naming the tool and the host, and the picker lists only what the
  server has. No local account, credential, account folder, path or API-key variable is sent and
  none is read: the tool uses the server's own login. Only plain locale and colour variables
  cross the wire. Other AI tools do not run in an SSH workspace.
- **Search and go to file.** Project search runs on the server and streams its hits (a new query
  or `esc` cancels the old one); go to file lists the server's files.
- **Git.** Branch, ahead/behind, the gutter and blame come from the server's `git`. Without `git`
  on the server one notice says so and everything else keeps working.

## Status, title and a dropped connection

The window title is `vr-ide — [SSH: host] <folder>`; the status row shows `SSH: host`
(`SSH: root@host` for root). The status row states:

| Status | Meaning |
|---|---|
| `SSH: host` | connected |
| `SSH: host — not responding` | no sign of the server for 15 s |
| `SSH: host — disconnected, reconnecting (n)` | the link dropped; vr-ide retries |
| `SSH: host — login needed` | ssh needs a new login before it can reconnect |
| `SSH: host — failed` | the tries are used up, or the failure cannot be retried |
| `SSH: host — closed` | the workspace was closed |

When the link drops, tabs and unsaved text stay and can be edited; a save says it was not
written and the tab stays modified. Terminal and AI tabs keep their last screen with "ended:
connection lost — Enter to restart" (Enter before the link is back says "not connected"; press it
again once the link is back). vr-ide reconnects on its own with waits of 1, 2, 4, 8, 16, 30, 60,
60, 60, 60 seconds (10 tries). If ssh needs a new login, the login tab opens once. After the last
try the status says "failed"; **SSH: Retry Connection** (`remote.retry` in the command list)
runs one more cycle.

When the connection is back, every open file is re-checked: unmodified files that changed are
reloaded, modified ones are flagged `[changed on server]` or `[deleted on server]` (the save
question follows), and one notice lists them. Explorer and git refresh. Enter in an ended terminal
tab starts a new login shell in the same folder; in an ended AI tab the same tool starts again
with its continue arguments. A save whose reply was lost in the drop is written exactly once.

Terminals and agents do not survive a drop: the helper ends their processes 60 seconds after it
sees the drop (stdin closed, or 30 s without a frame), so nothing of the window stays on the
server.

The reconnect stops and sends nothing when it reaches another server than the first connect
(install id or user id differs) or when a workspace folder is now a different directory. A
dialog explains it ("Not the Same Server", "Not the Same Folder"); your tabs and unsaved text stay
and **Disconnect** closes the workspace.

## Disconnect and close

`remote.disconnect` (**SSH: Disconnect**) and closing the window ask once when something would
be lost, naming it, for example "2 remote terminals, 1 agent" and unsaved files ("Discard keeps a
copy in the recovery folder"). After you confirm, the server processes end, the helper exits,
the ssh connection of this window is closed (`ssh -O exit`, its control socket is removed) and no
ssh process of the window is left. **Disconnect** returns to the empty welcome state. If a local
terminal or unsaved file remains the window says what to close first. A project replace in
progress must end before disconnecting.

## Forget an SSH target

**SSH: Forget Target…** (`remote.forget` in the command list, or the right-click menu of an
`SSH: <target>` section header) removes everything vr-ide keeps for that target, so the IDE no
longer offers it. One question names what goes, with **Cancel** selected:

- the SSH workspace and its section; a connected workspace is disconnected first, and its
  terminals, AI sessions and open files close (unsaved changes are not kept, the question names
  them);
- its entry in the saved session (written at once) and its rows in `remote-recent` and
  `ssh-recent`;
- the recovery copies of its unsaved server files that the question lists (count and names).
  The saved session keeps the server's host name and helper install id once the workspace has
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
  only when nothing else is left in it. When another vr-ide still runs that helper, nothing is
  removed and a notice says it was left in place; when a file cannot be removed, a notice says the
  helper stays. When the workspace is not connected, a notice says the helper stays on the server.

vr-ide never touches `~/.ssh` (keys, `known_hosts`, `config`) or your own ControlPath master, and
keeps no passwords. Another SSH workspace on the same server (the same helper) keeps that server's
helper and recovery copies, and other workspaces and windows are untouched. Connecting again later
is a new connect: a typed target or a `Host` of `~/.ssh/config`.

## Session restore

`vr-ide --session` after a remote window starts on the welcome screen, not connected. The
remote workspace (host and server folders) is kept only as a row of the recent remote list, in
`remote-recent` in the vr-ide state folder (a 0600 file, newest first, at most 20 entries), never as
a local folder, tab, expanded folder, terminal folder, AI session, recent file or recent
workspace. Pick the row to connect again; vr-ide never connects on its own at start. Unsaved
text of a remote window is kept in the recovery folder under a name that marks the host.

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
- To remove it, delete the folder (`rm -r ~/.vr-ide-server`). The next connect installs it again.

The connect copies the helper only when the same version is not installed there or its checksum
does not match; the sha256 of the file on the server must equal the hash compiled into vr-ide.
The server must not allow others to replace it: the folder (and every parent up to `$HOME`) must
be yours, not a link and not writable by group or others, or nothing is run.

### Where vr-ide gets the helper

In this order, using the first file whose size and sha256 match the values built into the app:

1. `<prefix>/share/vr-ide/server/<triple>/vr-server` next to the installed app
   (`scripts/install.sh` puts it there), or `server/<triple>/` beside the executable;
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
a static, stripped ELF. `scripts/install.sh` runs the build when zig is there, and otherwise
installs the app alone.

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

- **Place fence.** One window is one place. In a remote window no workspace path is read or
  written on the local disk, even when the same path exists locally: remote-capable commands act
  on the server, the others refuse (see below). A guard test runs every command and slash command
  against such a window and checks that the local copy is unchanged.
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
  except through ssh itself.
- **Local state.** No server path is stored as a local workspace path (see
  [Session restore](#session-restore)).

## Not available yet

In a remote window these say "<feature> is not available in an SSH workspace yet" (or the
feature's own note):

- replace in files and replace in a folder;
- AI changes review (keep/revert), AI accounts, usage, limits and switching, and AI session
  history; the AI team (`/team`);
- plain `/ssh` tabs (use the remote workspace itself);
- opening local folders, local workspace files, local recent files or recent workspaces, saving a
  workspace file;
- editing `settings.toml` and `keymap.toml`, and the key table, from a remote window;
- reattaching a terminal or agent after a drop (they restart instead);
- trash on the server, path completion for server paths, automatic connect at `--session`
  start, a command-line `--ssh` option, mixing local and remote folders in one window, macOS or
  BSD servers, port forwarding.

## Releasing the helper (maintainers)

The team only produces the files and the steps; publishing is yours. From a clean checkout of the
commit to release, with `zig` and `cargo-zigbuild` installed:

1. `scripts/build-server.sh --release` builds both helpers and writes `dist/release/vr-server-x86_64-unknown-linux-musl`,
   `dist/release/vr-server-aarch64-unknown-linux-musl`, `dist/release/SHA256SUMS` and rewrites the committed
   `crates/vr-remote/server-release.toml` (version, sha256 and size per triple). It runs none of
   the steps below.
2. Commit the manifest: `git add crates/vr-remote/server-release.toml`, then
   `git commit -m "Release the remote helper for v<version>"`.
3. Tag and push: `git tag v<version> && git push origin HEAD v<version>`.
4. Upload the three files to the `v<version>` release, for example
   `gh release create v<version> dist/release/vr-server-* dist/release/SHA256SUMS`.
5. Build or publish the app from that commit. It carries the release hashes and downloads the
   helper of its own version from that release when none is installed beside it.

The version in the manifest must equal the workspace version; `scripts/build-server.sh --check`
reports a mismatch.
