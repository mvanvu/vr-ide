# Spec — remote workspace over SSH, phase 1

has_ui: true (terminal UI and native window; no mockup round, design QA on the real build, as USER-3)
security_sensitive: true (threat model: 02_threat-model-remote.md, ids SEC-R1..SEC-R29)

Source: planner section A of `02_plan-remote-raw.md`, edited by the proxy review (R-PR) for the user's
answers D32–D36 and the threat model. Every edit is listed in `02_plan-remote.md` → `## Proxy review`.

## Goal
A vr-ide window can open folders on a remote Linux host the way VS Code Remote-SSH does (D9–D12,
D16–D19, D32–D36). The user picks a host, logs in once in a visible terminal, vr-ide copies a small
helper to the server and starts it over the system ssh. From then on the explorer, editing and saving,
terminals, AI agents, project search, go-to-file and the git views of that window work on the
server's folders. The window title shows `[SSH: host]`. If the connection drops, tabs keep their
text and vr-ide reconnects on its own; terminals and agents end at a drop and restart on Enter (D32).

## Scope — phase 1
- Entry points: welcome screen entry "SSH: Connect to Host…" (click + listed key), command
  `remote.connect`, slash `/remote [host]`.
- Host list: hosts of `~/.ssh/config` (existing bounded parser) and recent remote workspaces
  (host + folders, newest first), plus a typed `host` / `user@host` / `user@host:port` (D36 Q9).
  No free ssh option words here (those stay with plain `/ssh` tabs).
- First login in a visible terminal tab; ssh asks every question itself (host key, password,
  passphrase, 2FA). vr-ide owns one ssh ControlMaster per remote window (D17, D36 Q6); a
  `ControlPath` set in the user's ssh config is used and never sent `-O exit` (D36 Q10).
- Helper install and handshake with progress: probe (OS, arch, installed?), upload when missing or
  not matching, checksum, start (D10). Linux x86_64 and aarch64 only (D19).
- Helper binaries: built for both archs by `scripts/build-server.sh` (needs zig) or taken from the
  release: every release publishes both static helpers with their sha256; an app installed with
  `cargo install` (from the git repository or crates.io) carries those hashes and downloads the helper
  once over HTTPS on first connect, verifying size and sha256 before any use. Users never need zig (D34).
- Remote folder picker (the T5 popup reading the server's folders), then the window becomes a
  remote workspace; more folders of the same host can be added (`workspace.add_folder`, `/ws add`,
  the AI picker's "+ Add folder…" — all through the remote picker in a remote window).
- Explorer: list, expand, new file/folder, rename, copy/cut/paste/move, delete (permanent, after
  "Delete permanently on host?", D35), live updates from a server-side watcher.
- Open / edit / save / save as / reload with the existing changed-on-disk rules; save is
  compare-and-swap on the server.
- Terminals and `/run` on server PTYs; AI agent sessions on server PTYs (tool found on the server,
  the server's own AI login, D36 Q4).
- Project search and go-to-file on the server; git views (branch, ahead/behind, gutter, blame)
  from the server's git.
- Disconnect, automatic reconnect, close. At a drop, terminals and AI sessions end: their tabs keep
  the last screen with "ended: connection lost — Enter to restart"; the helper ends their processes
  60 s after it sees the drop (D32).
- Guard: in a remote window nothing reads or writes workspace paths on the local disk; features
  not yet remote-capable refuse with one notice.

## Out of scope (phase 2 list)
Terminal / agent reattach after a drop (D32: no socket in phase 1); replace in files and folder
replace; AI changes review (keep/revert); AI accounts, usage, limits, auto-switch and session history
for remote agents; trash on the server (D35); path completion for remote paths; opening local config
files in a remote window (D36 Q5); `.vr-workspace` files for remote workspaces; auto-connect on
`--session` start (D36 Q3); `vr-ide --ssh host` CLI; long-lived daemon; macOS/BSD servers; pruning
old helper versions (D36 Q12); port forwarding; server CPU/RAM on the welcome screen; search over
unsaved buffers; publishing a release (an outward step the maintainer runs; the team only produces
the files and the steps); mixed local + remote folders in one window (never: D11).

## User flows
1. **Connect.** Welcome "SSH: Connect to Host…" (or `/remote`) → host list (recent remote
   workspaces first, then config hosts; typing filters or names a new host) → Enter.
2. **Login.** A terminal tab "SSH login: host" opens and runs ssh. The user answers ssh's
   questions there. Cancel (ctrl+c / closing the tab) or a failed login returns to the unchanged
   local window with one notice.
3. **Install / handshake.** A progress popup shows the steps: "Checking the server" →
   "Downloading the helper (n %)" (only for an app without a local helper file and only once per
   version) → "Copying the helper (n %)" (skipped when the same version is installed and its
   checksum matches) → "Starting". Esc cancels and leaves nothing half-installed.
4. **Pick a folder.** The folder picker opens on the server's home folder (title "Open Folder on
   host"). A recent remote workspace row skips this step and opens its folders.
5. **Remote window.** If the local window has unsaved files or running terminals, the usual
   question is asked first. Connecting as root asks once more (D36 Q7). Then the window shows the
   remote folder; title `vr-ide — [SSH: host] folder`; the status row shows `SSH: host`
   (`SSH: root@host` for root).
6. **Work.** Explorer, tabs, terminals, AI sessions, search, go-to-file, git as in a local window.
7. **Drop.** Status `SSH: host — disconnected, reconnecting (n)`. Tabs stay, editing works, a save
   says it was not written. Terminal and AI tabs show "ended: connection lost — Enter to restart"
   (Enter before the link is back says "not connected"). vr-ide reconnects with backoff. If ssh needs
   a new login the login tab opens once.
8. **Back.** Status `SSH: host`. Changed open files are reloaded (unmodified) or flagged
   (modified); explorer and git refresh; Enter in an ended terminal tab starts a new shell in the same
   folder, in an ended AI tab the same tool with its continue arguments.
9. **Disconnect / close.** `remote.disconnect` or closing the window asks once, naming unsaved
   files and running terminals/agents; then the server processes end, the helper exits and the ssh
   master is closed. `remote.disconnect` returns to the empty welcome state.

## Screens and states (TUI and window)
| Screen | States |
|---|---|
| Welcome entry "SSH: Connect to Host…" | normal, focused, no ssh on PATH (notice on use) |
| Host list (palette-style) | recent + config hosts, filtered, empty ("no hosts in ~/.ssh/config; type user@host"), invalid target |
| Login terminal tab | asking, connected (tab hidden, kept alive), failed / cancelled |
| Progress popup | checking, downloading n %, copying n %, starting, error (message + "Details" with a sanitized tail), cancelled |
| Remote folder picker | listing, reading…, unreadable folder row, filtered, typed path |
| Status row segment | connected, stalled, disconnected/reconnecting (n), login needed, failed (Retry) |
| Dialogs | leave local window, delete permanently, link leaves the workspace (read-only once), connecting as root, different server on reconnect, close with running processes |
| Explorer rows | reading…, missing root, symlink leaving the root |
| Terminal / AI tab | running, ended: connection lost — Enter to restart, not connected (Enter while down), tool not found on host |

## Acceptance criteria
- AC-R1: Given a local window (also with zero folders), when the user activates the welcome entry
  "SSH: Connect to Host…", runs `remote.connect` or `/remote`, then a list shows recent remote
  workspaces and the hosts of `~/.ssh/config`; typing filters it; a typed target is checked by the
  existing target validator and a bad one shows "SSH: not a valid target". Window and `--tui`.
- AC-R2: Given a chosen host, when the connection starts, then ssh runs in a visible terminal tab
  and asks its own questions there; vr-ide never reads, stores or logs what is typed. When the
  login is cancelled or fails, the window is unchanged and one notice says so.
- AC-R3: Given a successful login, when the helper is not on the server, then it is copied to
  `~/.vr-ide-server/<version id>/vr-server` (directories 0700, file 0500, no sudo), its sha256
  matches the hash compiled into the app, and the progress popup shows each step. When the same
  version id is present and its checksum matches, no upload happens. The whole flow asks for
  authentication once.
- AC-R4: Given a server that is not Linux x86_64/aarch64, then nothing is uploaded and the message
  names the detected system. Given a noexec home, a full disk, a read-only home, a helper folder (or
  any parent up to `$HOME`) that is a link, owned by another user or writable by group/others, or no
  checksum tool, then the message names the cause and the folder, nothing is executed and no
  temporary file is left.
- AC-R5: Given a started helper, when the user picks a folder in the picker (server home first),
  then the window becomes a remote workspace: title `vr-ide — [SSH: host] <folder>`, status
  `SSH: host`, explorer on that folder. Local tabs are closed only after the usual unsaved
  question. Adding a folder in a remote window (`workspace.add_folder`, `/ws add`, `/ws open`, the AI
  picker's "+ Add folder…") picks and opens a folder of the same server, with the D31 nested-folder
  question on server paths.
- AC-R6: Given a remote window, when the user expands folders, creates, renames, copies, moves or
  deletes entries in the explorer, then the change happens on the server (delete asks "Delete
  permanently on host?" first) and never on the local disk; a change made on the server by
  another program shows in the explorer within 2 s.
- AC-R7: Given a remote file, when it is opened, edited and saved, then the server file holds the
  new bytes, written through a temporary file and a rename, with its mode kept (setuid/setgid
  dropped); BOM and line endings are preserved; a non-UTF-8 or binary file opens read-only; a file
  over 16 MiB (D36 Q8), a FIFO or a device is refused with a message.
- AC-R8: Given an open remote file that another program changed on the server, when the user
  saves, then the "changed on disk" question appears; "overwrite" replaces only the version the
  user was shown, and a still newer version asks again. No silent overwrite.
- AC-R9: Given a remote window, when a terminal is opened or `/run` is used, then the program runs
  on the server in the workspace folder with the user's login shell there; typing, paste, resize
  and colours work; closing the tab ends that program's process group on the server.
- AC-R10: Given a remote window, when an AI session is started, then the tool (`claude` or `codex`)
  runs on the server (found on absolute entries of the server's PATH); a tool that is not installed
  there gives one notice naming the tool and the host. No local credential, account folder, local path
  or API-key variable is sent, and no local account folder is read. The account menu, usage, history
  and changes review say they are not available in an SSH workspace.
- AC-R11: Given a remote window, when the user searches the project, then the search runs on the
  server, results stream in, a new query or Esc cancels the old one, and Enter on a hit opens the
  remote file at the match. Go-to-file lists the server's files.
- AC-R12: Given a git repo on the server, then branch, ahead/behind, the gutter and blame show the
  server's state; given no `git` on the server, one notice says so and everything else works.
- AC-R13: Given a connected remote window, when the link drops (ssh killed, network gone), then
  within 15 s the status shows "disconnected, reconnecting"; tabs and unsaved text stay and can be
  edited; a save answers "not saved: disconnected" and the tab stays modified; vr-ide retries with
  backoff 1, 2, 4, 8, 16, 30, 60 s (at most 10 tries) and asks for a login again only when ssh needs
  one (the login tab opens once per cycle, not in a loop); after the last try the status shows
  "failed" with a Retry action.
- AC-R14: Given a reconnect, then every open file is re-checked: unmodified files that changed are
  reloaded, modified ones are marked changed-on-disk (the save question follows), one notice lists
  the changed files; a save whose reply was lost in the drop ends up written exactly once; explorer
  and git views refresh.
- AC-R15 (D32): Given a drop, then terminal and AI tabs keep their last screen with "ended:
  connection lost — Enter to restart" as soon as the drop is detected; Enter while disconnected
  shows "not connected"; after the reconnect Enter starts a new login shell in the same folder (AI:
  the same tool with its continue arguments). No process of the window is left on the server 70 s
  after the helper sees the drop (stdin end, or 30 s without a frame).
- AC-R16: Given a remote window with running terminals/agents or unsaved files, when the user
  closes it or runs `remote.disconnect`, then one question names them ("2 remote terminals, 1
  agent"); after confirming, the server processes end, the helper exits, `ssh -O exit` closes the
  master, the control socket file is gone and no ssh process of this window is left on the local
  machine.
- AC-R17: Given a remote window whose folder path also exists on the local disk, when any registered
  command, slash command or explorer action is run, then no workspace path is read or written on the
  local disk: remote-capable commands act on the server, the others show "<feature> is not available
  in an SSH workspace yet". Running every command against such a window leaves the local copy
  unchanged (guard test).
- AC-R18: Given a reconnect that reaches a server whose install id or user id differs from the first
  connection, or a workspace folder that is now a different directory (device/inode), then vr-ide
  stops, sends no save and says the server or folder is not the same one.
- AC-R19: Given a local window, plain `/ssh` tabs behave as before (`-o ControlMaster=no`, login
  marker, recent lines); a remote window refuses plain `/ssh` tabs with one notice.
- AC-R20: Given a remote window, then no server path is stored as a local workspace folder, open tab,
  expanded explorer folder, terminal folder, AI session folder, recent file or recent workspace; the
  recent remote list is a 0600 file; `vr-ide --session` after a remote window starts on the welcome
  screen with that remote workspace as a recent row (no automatic connection, D36 Q3); recovery copies
  of remote buffers stay in the recovery folder with a name that marks the host.
- AC-R21 (D34): Given `scripts/build-server.sh` was run, then static helpers for x86_64 and aarch64
  exist with a manifest, and an app built afterwards carries their sha256. Given
  `scripts/build-server.sh --release`, then the release files (both helpers, `SHA256SUMS`) are written
  and the committed release manifest holds their sha256 and size. Given an app built from the source
  without a local helper file, when it connects, then it downloads the helper of its own version over
  HTTPS from the project's release URL, checks size and sha256 against the compiled values before
  keeping it, and never uploads a file that does not match; with the download off or failing, the
  message says how to get the helper. A helper file beside the app that does not match refuses before
  anything is uploaded.
- AC-R22: Given bad data from the server side (oversized frame, unknown frame kind, bytes before
  the start marker beyond the limit, a path that is not beneath a workspace folder), then the
  connection ends with one notice; no panic, no local file is written, and no file content,
  password or command line appears in notices or logs.
- AC-R23: README / docs describe connecting, what is installed on the server and where, what is
  not available yet, the one-login behaviour, the drop behaviour (terminals end), how the helper is
  built or downloaded, and the release steps for the maintainer.

## Edge cases
- The login shell prints a banner or MOTD, or is fish/csh: the start marker and fixed one-line
  `sh -c` scripts make this harmless.
- Two windows connect to the same host at once: each has its own master and login; concurrent
  installs both end with one valid helper.
- The user has their own `ControlPath`: it is used, vr-ide adds none and never closes that master.
- State directory path too long for a socket (about 100 bytes): `$XDG_RUNTIME_DIR/vr-ide/cm` is
  used; if that is missing too, connecting refuses. Never `/tmp`.
- Connecting as root: one confirmation, and the status shows `SSH: root@host`.
- A symlink inside the workspace that leaves it: shown as a link; opening asks once and opens
  read-only; saving through it is refused.
- A folder with more than 20,000 entries: the first 20,000 and a "… more not shown" row.
- A save larger than the limit, a save onto a read-only file, a target on a mount where rename
  fails (EBUSY / EXDEV): refused with the reason; nothing is truncated.
- A file changing while it is read: the read is repeated (up to 3 times), then an error.
- The helper is killed by an administrator, or its folder is wiped while connected: reconnect
  reinstalls once; bounded retries, then "failed" with Retry.
- systemd-logind kills the user's processes at session end: nothing changes for the user
  (terminals end at a drop anyway; the reconnect starts a fresh helper).
- `git` missing, or the workspace is inside a parent repository above the folder.
- The local machine sleeps: on wake the stalled check fires and the reconnect follows.
- The same path string exists on the local disk (same user name on both machines): the guard of
  AC-R17 keeps reads and writes off it; the guard test runs exactly this case.
- Window closed while the progress popup or the login tab is open: the master is closed and
  temporary upload files are removed.
- Paths that are not UTF-8 on the server: listed and opened by their bytes; shown with `?`.
- `remote.connect` in a remote window: one notice "Already connected to host — disconnect first or
  open a new window" (one window = one place, D11).
- No `curl` on the local machine and no local helper file: the message names both ways to get the
  helper (install curl, or run `scripts/build-server.sh`).
- A save in flight when the link drops: the old helper finishes it only if the whole transfer
  arrived; the resend after the reconnect then finds the same bytes and does not write again.

## Non-functional limits
- Frame body ≤ 256 KiB; data chunks ≤ 64 KiB; at most 64 open streams per connection (long-lived
  PTY and watch streams included); every string and list field of the wire has a stated cap.
- Remote open and save ≤ 16 MiB per file (message above that); listing ≤ 20,000 entries;
  file list for go-to-file ≤ 200,000 paths; search ≤ 10,000 hits, ≤ 8 MiB of results, 30 s.
- At most 16 server PTYs (terminals + agents) per window; PTY output is flow-controlled (256 KiB
  credit window); PTY input queued on the server ≤ 1 MiB per PTY.
- Heartbeat every 5 s; client stalled after 15 s without any frame; the helper treats 30 s without a
  frame like a drop.
- Before the start marker: at most 64 KiB and 15 s.
- Reconnect backoff 1, 2, 4, 8, 16, 30, 60, 60, 60, 60 s (10 tries), at most one reinstall per cycle,
  then "failed".
- No call waits on the UI thread longer than 300 ms; slower answers arrive as jobs.
- Helper binary: static, target ≤ 8 MiB per arch stripped; first install over a 1 Mbit/s link
  under 90 s; a reused install connects in under 3 s after login on a LAN.
- No listening socket of any kind anywhere (D32, SEC-R4); nothing in `/tmp`; no sudo; no credential
  leaves the local machine; logs hold event names, sizes and error kinds only.
- The only network access of vr-ide itself is the one-time helper download from the fixed HTTPS
  release URL (off with `remote.helper_download = false`).

## Open questions
None open. Q1 → D32 (no socket), Q2 → D35, Q3–Q10 and Q12 → D36, Q11 → D33 (user-level sshd for
QC once the user has installed openssh-server; the opt-in test skips with a visible reason
otherwise). One proxy reading to confirm on return: how "cargo install fetches" is done (download on
first connect, not inside `cargo install`) — see `02_plan-remote.md` → Proxy review, item P-3.
