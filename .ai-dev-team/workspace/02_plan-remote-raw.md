# Remote workspace over SSH, phase 1: spec, plan, task board, open questions

Three documents follow for you to save: `01_spec-remote.md` (A), `02_plan-remote.md` (B), the `02_tasks.md` rows R1–R32 (C), then risks and open questions (D). Nothing was written or run beyond read-only inspection.

## Read this first

**One contradiction needs the user before the board is final.** D19 says server processes are cleaned 60 s after a drop "so a quick reconnect keeps terminals". With a stdio-only helper and no socket, a new ssh channel cannot reach the old helper's PTYs, so the 60 s would only leave unseen agents running. The plan includes a small resume path as the proposed default (Q1): the detached helper opens a 0600 unix socket in its 0700 dir for 60 s. This softens research A5 ("zero listening sockets"), so the threat model must cover it. If the user says no, R16 is dropped, R21 shrinks, and AC-R15 becomes "terminals end at the drop".

**Facts found that change the brief:**
- **No sshd on this machine.** Only `/usr/bin/ssh` is installed, so a localhost-sshd test cannot run by default. Test strategy is in-process server, a real helper child process with a fake `ssh` shim, and one opt-in sshd test (`#[ignore]`).
- **Cross toolchain is already present.** `zig` and `cargo-zigbuild` are on PATH and both musl targets are installed.
- **One window is one process.** New windows start a new process (`crates/vr-ide/src/event_loop.rs:555`, `desktop.rs:365`). This makes a process-wide "remote fence" sound; it is the main guard against a missed path writing to local disk.
- **T5's picker already takes a reader.** `FolderPicker::with_reader(start, home, reader, wait)` exists in the T5 worktree, so the remote folder picker reuses it.
- **`Document` does its own disk I/O.** `crates/vr-core/src/document.rs` open/save/reload/check_disk all hit local disk by path. A remote document therefore needs a byte-level API plus a hard refusal of the local save path (task R3).
- **`postcard` needs a version check.** `cargo search` lists 2.0.0-rc.1 as newest; the plan pins stable 1.2.0 (from the research), which R1 must confirm with `cargo info`.

**Two places I departed from the research:**
- Go-to-file is in scope, not refused. The server streams the file list and the client reuses `FileIndex::from_paths`.
- The helper opens PTYs with `rustix`, not `portable-pty`, so the static musl build stays pure Rust.

---

# A. `01_spec-remote.md`

```markdown
# Spec — remote workspace over SSH, phase 1

has_ui: true (terminal UI and native window; no mockup round, design QA on the real build, as USER-3)
security_sensitive: true (threat model: 02_threat-model-remote.md, ids SEC-R…)

## Goal
A vr-ide window can open folders on a remote Linux host the way VS Code Remote-SSH does (D9–D12,
D16–D19). The user picks a host, logs in once in a visible terminal, vr-ide copies a small helper
to the server and starts it over the system ssh. From then on the explorer, editing and saving,
terminals, AI agents, project search, go-to-file and the git views of that window work on the
server's folders. The window title shows `[SSH: host]`. If the connection drops, tabs keep their
text and vr-ide reconnects on its own.

## Scope — phase 1
- Entry points: welcome screen entry "SSH: Connect to Host…" (click + listed key), command
  `remote.connect`, slash `/remote [host]`.
- Host list: hosts of `~/.ssh/config` (existing bounded parser) and recent remote workspaces
  (host + folders, newest first), plus a typed `host` / `user@host` / `user@host:port`.
  No free ssh option words here (those stay with plain `/ssh` tabs).
- First login in a visible terminal tab; ssh asks every question itself (host key, password,
  passphrase, 2FA). vr-ide owns one ssh ControlMaster per remote window (D17).
- Helper install and handshake with progress: probe (OS, arch, installed?), upload when missing or
  not matching, checksum, start (D10). Linux x86_64 and aarch64 only (D19).
- Remote folder picker (the T5 popup reading the server's folders), then the window becomes a
  remote workspace; more folders of the same host can be added (`workspace.add_folder`).
- Explorer: list, expand, new file/folder, rename, copy/cut/paste/move, delete (permanent, after a
  confirmation), live updates from a server-side watcher.
- Open / edit / save / save as / reload with the existing changed-on-disk rules; save is
  compare-and-swap on the server.
- Terminals and `/run` on server PTYs; AI agent sessions on server PTYs (tool found on the server).
- Project search and go-to-file on the server; git views (branch, ahead/behind, gutter, blame)
  from the server's git.
- Disconnect, automatic reconnect, terminals kept for 60 s (see open question Q1), close.
- Guard: in a remote window nothing reads or writes workspace paths on the local disk; features
  not yet remote-capable refuse with one notice.
- Build: static musl helpers for both archs, shipped beside the app, hashes compiled into the app.

## Out of scope (phase 2 list)
Replace in files and folder replace; AI changes review (keep/revert); AI accounts, usage, limits,
auto-switch and session history for remote agents; trash on the server; path completion for
remote paths; opening local config files in a remote window; `.vr-workspace` files for remote
workspaces; auto-connect on `--session` start; `vr-ide --ssh host` CLI; long-lived daemon (agents
surviving more than 60 s without a connection); macOS/BSD servers; pruning old helper versions;
port forwarding; server CPU/RAM on the welcome screen; search over unsaved buffers; mixed
local + remote folders in one window (never: D11).

## User flows
1. **Connect.** Welcome "SSH: Connect to Host…" (or `/remote`) → host list (recent remote
   workspaces first, then config hosts; typing filters or names a new host) → Enter.
2. **Login.** A terminal tab "SSH login: host" opens and runs ssh. The user answers ssh's
   questions there. Cancel (ctrl+c / closing the tab) or a failed login returns to the unchanged
   local window with one notice.
3. **Install / handshake.** A progress popup shows the steps: "Checking the server" → "Copying the
   helper (n %)" (skipped when the same version is installed and its checksum matches) →
   "Starting". Esc cancels and leaves nothing half-installed.
4. **Pick a folder.** The folder picker opens on the server's home folder (title "Open Folder on
   host"). A recent remote workspace row skips this step and opens its folders.
5. **Remote window.** If the local window has unsaved files or running terminals, the usual
   question is asked first. Then the window shows the remote folder; title
   `vr-ide — [SSH: host] folder`; the status row shows `SSH: host`.
6. **Work.** Explorer, tabs, terminals, AI sessions, search, go-to-file, git as in a local window.
7. **Drop.** Status `SSH: host — disconnected, reconnecting (n)`. Tabs stay, editing works, a save
   says it was not written. vr-ide reconnects with backoff. If ssh needs a new login the login
   tab opens once.
8. **Back.** Status `SSH: host`. Changed open files are reloaded (unmodified) or flagged
   (modified); explorer and git refresh; terminals continue (within 60 s) or show "ended:
   connection lost — Enter to restart".
9. **Disconnect / close.** `remote.disconnect` or closing the window asks once, naming unsaved
   files and running terminals/agents; then the server processes end, the helper exits and the ssh
   master is closed. `remote.disconnect` returns to the empty welcome state.

## Screens and states (TUI and window)
| Screen | States |
|---|---|
| Welcome entry "SSH: Connect to Host…" | normal, focused, no ssh on PATH (notice on use) |
| Host list (palette-style) | recent + config hosts, filtered, empty ("no hosts in ~/.ssh/config; type user@host"), invalid target |
| Login terminal tab | asking, connected (tab hidden, kept alive), failed / cancelled |
| Progress popup | checking, copying n %, starting, error (message + "Details" with a cleaned tail), cancelled |
| Remote folder picker | listing, reading…, unreadable folder row, filtered, typed path |
| Status row segment | connected, stalled, disconnected/reconnecting (n), login needed, failed (Retry) |
| Dialogs | leave local window, delete permanently, link leaves the workspace (read-only once), connecting as root, different server on reconnect, close with running processes |
| Explorer rows | reading…, missing root, symlink leaving the root |
| Terminal / AI tab | running, ended: connection lost, tool not found on host |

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
  names the detected system. Given a noexec home, a full disk, a read-only home, a helper folder
  that is a link or writable by others, or no checksum tool, then the message names the cause and
  the folder, and no temporary file is left.
- AC-R5: Given a started helper, when the user picks a folder in the picker (server home first),
  then the window becomes a remote workspace: title `vr-ide — [SSH: host] <folder>`, status
  `SSH: host`, explorer on that folder. Local tabs are closed only after the usual unsaved
  question.
- AC-R6: Given a remote window, when the user expands folders, creates, renames, copies, moves or
  deletes entries in the explorer, then the change happens on the server (delete asks "Delete
  permanently on host?" first) and never on the local disk; a change made on the server by
  another program shows in the explorer within 2 s.
- AC-R7: Given a remote file, when it is opened, edited and saved, then the server file holds the
  new bytes, written through a temporary file and a rename, with its mode kept; BOM and line
  endings are preserved; a non-UTF-8 or binary file opens read-only; a file over the size limit, a
  FIFO or a device is refused with a message.
- AC-R8: Given an open remote file that another program changed on the server, when the user
  saves, then the "changed on disk" question appears; "overwrite" replaces only the version the
  user was shown, and a still newer version asks again. No silent overwrite.
- AC-R9: Given a remote window, when a terminal is opened or `/run` is used, then the program runs
  on the server in the workspace folder with the user's login shell there; typing, paste, resize
  and colours work; closing the tab ends that program's process group on the server.
- AC-R10: Given a remote window, when an AI session is started, then the tool runs on the server
  (found on the server's PATH); a tool that is not installed there gives one notice naming the
  tool and the host. No local credential, account folder or API-key variable is sent. The account
  menu, usage and changes review say they are not available in an SSH workspace.
- AC-R11: Given a remote window, when the user searches the project, then the search runs on the
  server, results stream in, a new query or Esc cancels the old one, and Enter on a hit opens the
  remote file at the match. Go-to-file lists the server's files.
- AC-R12: Given a git repo on the server, then branch, ahead/behind, the gutter and blame show the
  server's state; given no `git` on the server, one notice says so and everything else works.
- AC-R13: Given a connected remote window, when the link drops (ssh killed, network gone), then
  within 15 s the status shows "disconnected, reconnecting"; tabs and unsaved text stay and can be
  edited; a save answers "not saved: disconnected" and the tab stays modified; vr-ide retries with
  backoff and asks for a login again only when ssh needs one (the login tab opens once, not in a
  loop); after the retry limit the status shows "failed" with a Retry action.
- AC-R14: Given a reconnect, then every open file is re-checked: unmodified files that changed are
  reloaded, modified ones are marked changed-on-disk (the save question follows), one notice lists
  the changed files; a save whose reply was lost in the drop ends up written exactly once; explorer
  and git views refresh.
- AC-R15 (default of Q1): Given a drop, when the connection is back within 60 s, then terminals
  and AI sessions are still running and show the output produced meanwhile; when it takes longer,
  their tabs keep the last screen with "ended: connection lost — Enter to restart" and no process
  of the window is left on the server 70 s after the drop.
- AC-R16: Given a remote window with running terminals/agents or unsaved files, when the user
  closes it or runs `remote.disconnect`, then one question names them; after confirming, the server
  processes end, the helper exits, `ssh -O exit` closes the master, the control socket file is
  gone and no ssh process of this window is left on the local machine.
- AC-R17: Given a remote window, when any registered command or slash command is run, then no
  workspace path is read or written on the local disk: remote-capable commands act on the server,
  the others show "<feature> is not available in an SSH workspace yet". Running every command
  against a remote window leaves the local disk unchanged (guard test).
- AC-R18: Given a reconnect that reaches a server whose install id differs from the first
  connection, then vr-ide stops, sends no save and says the server is not the same one.
- AC-R19: Given a local window, plain `/ssh` tabs behave as before (`-o ControlMaster=no`, login
  marker, recent lines); a remote window refuses plain `/ssh` tabs with one notice.
- AC-R20: Given a remote window, then no server path is stored as a local workspace folder, recent
  file or recent workspace; the recent remote list is a 0600 file; `vr-ide --session` after a
  remote window starts on the welcome screen with that remote workspace as a recent row (no
  automatic connection).
- AC-R21: Given `scripts/build-server.sh` was run, then static helpers for x86_64 and aarch64 exist
  with a manifest, and an app built afterwards carries their sha256. Given an app built without
  them, or a helper file beside the app that does not match, connecting refuses with a clear
  message before anything is uploaded.
- AC-R22: Given bad data from the server side (oversized frame, unknown frame kind, bytes before
  the start marker beyond the limit, a path that is not beneath a workspace folder), then the
  connection ends with one notice; no panic, no local file is written, and no file content,
  password or command line appears in notices or logs.
- AC-R23: README / docs describe connecting, what is installed on the server and where, what is
  not available yet, the one-login behaviour and how the helper is built.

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
- systemd-logind kills the user's processes at session end: terminals end with the drop (the
  reconnect starts a fresh helper).
- `git` missing, or the workspace is inside a parent repository above the folder.
- The local machine sleeps: on wake the stalled check fires and the reconnect follows.
- The same path string exists on the local disk (same user name on both machines): the guard of
  AC-R17 is what keeps writes off it.
- Window closed while the progress popup or the login tab is open: the master is closed and
  temporary upload files are removed.
- Paths that are not UTF-8 on the server: listed and opened by their bytes; shown with `?`.

## Non-functional limits
- Frame body ≤ 256 KiB; data chunks 64 KiB; at most 64 open requests per connection.
- Remote open and save ≤ 16 MiB per file (message above that); listing ≤ 20,000 entries;
  file list for go-to-file ≤ 200,000 paths; search limits as the local search.
- At most 32 server PTYs per window; PTY output is flow-controlled (256 KiB window).
- Heartbeat every 5 s; stalled after 15 s without an answer; server side detaches after 45 s
  without a frame.
- Reconnect backoff 1, 2, 4, 8, 15, 30 s, at most 20 tries or 10 minutes, then "failed".
- No call waits on the UI thread longer than 300 ms; slower answers arrive as jobs.
- Helper binary: static, target ≤ 8 MiB per arch stripped; first install over a 1 Mbit/s link
  under 90 s; a reused install connects in under 3 s after login on a LAN.
- No listening TCP socket anywhere; nothing in `/tmp`; no sudo; no credential leaves the local
  machine; logs hold event names, sizes and error kinds only.

## Open questions
See "Risks and open questions" (Q1–Q12) with a proposed default each.
```

---

# B. `02_plan-remote.md`

```markdown
# Design: remote workspace over SSH — phase 1

## Overview
Three new crates and five small seams. `vr-proto` is the wire contract. `vr-server` is the helper
(static musl binary, stdio only). `vr-remote` is the client: ssh bootstrap, session, adapters,
reconnect. The existing crates get one seam each: vr-core (byte-level `Document`, the remote
fence), vr-fs (`WorkspaceFs` trait + `LocalFs`), vr-term (`Terminal::attach`), vr-git (`GitExec`),
and vr-ide (a `Place` on `App`, a command guard, the connect UI). In a local window every call
goes through `LocalFs`, which only delegates to today's functions, so local behaviour is unchanged.

UI route: TUI screens are built against `vr-remote`'s testkit (the real server library running
in-process over a pipe pair), then exercised end to end in R30. No fake web adapter applies.

## Components (affected / new)
| Component | New / changed | Role |
|---|---|---|
| `crates/vr-proto` | new lib | frames, messages, limits, start marker, version |
| `crates/vr-server` | new lib + bin | helper: connection loop, fs, save, PTY, search, watch, git, detach/resume |
| `crates/vr-remote` | new lib | ssh argv + ControlMaster, install, `Session`, `Remote` facade, `RemoteFs`, PTY/git/search adapters, supervisor, testkit |
| `crates/vr-core` | changed | `Document::from_bytes/to_bytes/mark_saved_at`, `Backing`, `fence` module |
| `crates/vr-fs` | changed | `place.rs`: `WorkspaceFs`, `WatchSet`, `LocalFs`, conformance tests; fence checks |
| `crates/vr-term` | changed | `Terminal::attach(PtyLink)`, `PtyControl` |
| `crates/vr-git` | changed | `GitExec` trait, exported `LocalRunner`, `READ_COMMANDS` |
| `crates/vr-search` | changed (one line) | fence check in the walk and in replace |
| `crates/vr-ide` | changed | `place.rs`, command guard, fs/terminal/AI/search/git wiring, connect flow, status, session |
| `scripts/build-server.sh`, `scripts/install.sh` | new | cross build, manifest, install layout |

## Data model (files on disk)
- Server: `<install dir>/` (default `$HOME/.vr-ide-server`, 0700) holding `<version id>/vr-server`
  (0500), `install-id` (16 random bytes, 0600, made on first run) and `run/` (0700, resume
  sockets). `version id = <crate version>-<first 12 hex of the helper's sha256>`, so two different
  helper builds never share a directory even while the crate version stays 0.1.0.
- Local state dir: `cm/<pid>-<6 hex>` (control sockets, dir 0700), `remote-recent` (0600, at most
  20 entries `{host, folders, last_used}`, ignored when others can write it, same rules as
  `ssh-recent`).
- `session.toml`: new optional `[remote] host = "…", folders = […]`; when present `roots` is
  written empty.
- App build: `dist/server/<triple>/vr-server` and `dist/server/manifest.toml`
  (`[[build]] triple, sha256, size`), read by `crates/vr-remote/build.rs`.

## Contracts

### Wire (vr-proto)
Start marker, server → client, once: `\0VRS1 <nonce>\n`. `nonce` is 32 lowercase hex characters
made by the client and passed to the helper as an argument. The client drops everything before the
marker (at most 64 KiB and 10 s, else `StartGarbage`) and sends nothing until it has seen it.

Frame: `len: u32 LE` (body bytes, 0..=262144) · `stream: u32 LE` · `kind: u8` · body.

| kind | name | dir | body |
|---|---|---|---|
| 1 | Req | c→s | postcard `Request`; opens `stream` (client ids rise, never reused) |
| 2 | Res | s→c | postcard `Result<Response, RpcError>`; closes the stream |
| 3 | Evt | s→c | postcard `Event` on an open stream |
| 4 | Data | both | raw bytes on an open stream (≤ 65536) |
| 5 | End | both | empty; end of Data in that direction |
| 6 | Cancel | c→s | empty; the server answers `Res(Err(Cancelled))` |
| 7 | Credit | c→s | `u32 LE`: more Data bytes the server may send on this stream (PTY output) |
| 8 | Ping | c→s | `u64 LE`, stream 0 |
| 9 | Pong | s→c | the same `u64`, stream 0 |

An oversized frame, an unknown kind, a frame for an unknown stream (except late frames of a
stream the receiver cancelled), or a first request other than `Hello` is a protocol error: the
side that sees it closes the connection.

Paths are bytes (`Vec<u8>`, 1..=4096, no NUL). A workspace path is `(root: u32, rel: Vec<u8>)`;
`rel` has no leading `/`, no `.` or `..` components, and may be empty for the root.

    pub const PROTO: u16 = 1;
    enum Request {
      Hello { proto: u16, client: String, resume: Option<Resume> },
      OpenRoot { path: Vec<u8> }, CloseRoot { root: u32 },
      Browse { dir: Vec<u8>, hidden: bool },
      List { root: u32, rel: Vec<u8>, hidden: bool, ignored: bool },
      Stat { root: u32, rel: Vec<u8> },
      Hash { root: u32, rel: Vec<u8> },
      Read { root: u32, rel: Vec<u8>, allow_outside: bool, max: u64 },
      Write { root: u32, rel: Vec<u8>, expect: Expect, save_id: [u8; 16], size: u64,
              sha256: [u8; 32], new_mode: Option<u32> },
      Create { root: u32, rel: Vec<u8>, dir: bool },
      Rename { root: u32, from: Vec<u8>, to_root: u32, to: Vec<u8> },
      Copy { root: u32, from: Vec<u8>, to_root: u32, to: Vec<u8> },
      Delete { root: u32, rels: Vec<Vec<u8>> },
      Watch, WatchSet { add: Vec<WatchItem>, remove: Vec<WatchItem> },
      Search { roots: Vec<u32>, scope: Option<(u32, Vec<u8>)>, query: QueryWire },
      FileList { roots: Vec<u32> },
      GitRun { cwd: Vec<u8>, args: Vec<Vec<u8>>, stdin: Option<Vec<u8>>, timeout_ms: u32, max_output: u64 },
      GitProbe { paths: Vec<Vec<u8>> },
      Which { names: Vec<String> },
      PtyOpen { root: Option<u32>, rel: Vec<u8>, program: Program, env: Vec<(String, Vec<u8>)>,
                cols: u16, rows: u16, px: (u16, u16) },
      PtyResize { pty: u32, cols: u16, rows: u16, px: (u16, u16) },
      PtySignal { pty: u32, sig: PtySig },            // Hup | Kill
      Shutdown,
    }
    struct Resume { session: [u8; 16], secret: [u8; 32], ptys: Vec<(u32, u64)> }  // (pty stream, bytes received)
    enum Expect { Token(Token), Absent }
    struct Stamp { dev: u64, ino: u64, size: u64, mtime_ns: i128, ctime_ns: i128, mode: u32 }
    struct Token { stamp: Stamp, sha256: [u8; 32] }
    enum Program { Shell, Exec { program: Vec<u8>, args: Vec<Vec<u8>> } }
    enum Response {
      Welcome { proto: u16, server: String, os: String, arch: String, user: String, uid: u32,
                host: String, home: Vec<u8>, shell: Vec<u8>, install_id: [u8; 16],
                session: [u8; 16], secret: [u8; 32], resumed: bool, git: Option<String> },
      Root { root: u32, real: Vec<u8> }, Ok,
      Dir { entries: Vec<DirEntry>, truncated: bool },     // DirEntry { name, kind, ignored }
      Stat(FileStat),                                      // { kind, stamp }
      Token(Token),
      ReadDone { token: Token, outside: bool },
      Written { token: Token },
      Deleted(Vec<Result<(), RpcError>>),
      SearchDone { files: u64, matches: u64, elapsed_ms: u64, errors: Vec<String> },
      FileListDone { truncated: bool },
      GitDone { code: i32, stderr: Vec<u8>, truncated: bool },
      Probes(Vec<Option<PathProbe>>),                      // { is_dir, len, mtime_ns, head: Option<String> }
      Found(Vec<Option<Vec<u8>>>),
      PtyExit { code: Option<i32>, signal: Option<i32> },
    }
    enum Event {
      Fs(FsWire),                                          // Modified | Created | Removed | Renamed | Rescan | Error
      SearchBatch(Vec<MatchWire>), Files(Vec<(u32, Vec<u8>)>),
      PtyStarted { pid: u32 }, PtyFg { shell: bool, pgid: u32 }, PtyGap { lost: u64 },
    }
    enum RpcError {
      NotFound, Denied, NotDir, IsDir, Exists, NotRegular, TooLarge { size: u64, max: u64 },
      OutsideRoot { target: Vec<u8> }, BadPath, Conflict { current: Option<Stamp> },
      ChangedWhileReading, Busy(String), Unsupported, Cancelled, Timeout,
      NoGit, GitRefused, ResumeRefused, Proto { server: u16 },
      Io { kind: u8, msg: String },                        // msg ≤ 256, never file content
      BadRequest(String),
    }

Stream shapes:
- `Read`: Data* · End · `Res(ReadDone)`. The token is hashed over the bytes sent; the stamp is
  taken before and after, and a difference gives `ChangedWhileReading`.
- `Write`: `Req` · Data* · End (client) · `Res(Written | Err(Conflict | TooLarge | …))`.
- `PtyOpen`: `Evt(PtyStarted)`, then Data both ways and `Evt(PtyFg)` on change, then `Res(PtyExit)`.
- `Search`, `FileList`, `Watch`: `Evt`* then `Res` (`Watch` ends only by Cancel).
- `GitRun`: stdout as Data*, then `Res(GitDone)`.

Seams (server capability → client task that consumes it):
| Server capability | Server task | Client adapter | vr-ide task and screen |
|---|---|---|---|
| Hello / Welcome | R5 | R6 | R28 progress popup; R29 status |
| Browse | R10 | R17 | R28 remote folder picker |
| OpenRoot, List, Stat, Hash, Read | R10 | R17 | R22 explorer; R23 open |
| Write, Create, Rename, Copy, Delete | R15 | R17 | R23 save + conflict prompt; R22 explorer ops |
| Watch / WatchSet | R12 | R17 | R22 explorer + open-file watch; R27 `.git` watch |
| Search | R12 | R19 | R26 search panel |
| FileList | R12 | R19 | R22 go-to-file |
| GitRun, GitProbe | R13 | R19 | R27 git views |
| Which | R11 | R18 | R25 AI picker |
| PtyOpen / Resize / Signal, Credit | R11 | R18 | R24 terminals; R25 AI |
| Resume, PtyGap, detach | R16 | R21 | R29 status + "ended: connection lost" |
| Shutdown | R5 / R11 | R6 | R29 close question |
| Errors `Conflict`, `OutsideRoot`, `TooLarge`, `NoGit`, `Proto` | R10 / R15 / R13 / R5 | R17 / R19 / R6 | R23 prompts; R27 notice; R28 reinstall |

### vr-server (helper)
- `vr-server --stdio --nonce <hex32> [--resume <session hex32>]`; `vr-server --version`.
  `main` sets umask 077, `PR_SET_DUMPABLE 0`, `RLIMIT_CORE 0`, `PR_SET_CHILD_SUBREAPER`, ignores
  SIGPIPE, then calls `vr_server::serve(reader, writer, ServeOptions)`. The library entry sets no
  process-global state, so tests and the testkit can run it in-process.
- Writer: one thread, two queues. Interactive (Res, Evt, Pong, PTY Data) goes before bulk (Read /
  GitRun Data, SearchBatch, Files). Bulk waits at most one 64 KiB frame.
- Path resolution: `resolve(root, rel) -> OwnedFd` with `openat2(RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS)`.
  On ENOSYS (kernel older than 5.6) it walks components with `O_NOFOLLOW` and rejects `..`.
  Reads allow a link that leaves the root only with `allow_outside: true` (then
  `ReadDone.outside = true`). Writes and file operations never follow one. `Browse` takes an
  absolute path and returns names and kinds only. (SEC-R?: path resolution, symlink policy)
- Read: `fstat` first (regular files only, size ≤ `max`), `O_NONBLOCK` open, chunked.
- Write: temp file in the target's directory (`openat` with `O_CREAT|O_EXCL`, 0600) → receive,
  check `size` and `sha256` (a torn transfer is thrown away) → fsync → take `flock` on the
  directory fd → re-check `expect` (stamp first; hash only when the stamp differs) → `fchmod` /
  `fchown` to the old file's values (best effort) → `renameat` → fsync the directory. If the file
  already holds exactly `sha256`, the answer is `Written` without a rewrite: this is what makes a
  re-sent save harmless. `save_id` drops a duplicate of a request still running. EBUSY / EXDEV on
  rename → `Io` with the reason, old file untouched. (SEC-R?: save CAS)
- File operations: `Create` uses `O_EXCL` / `mkdirat` and makes parents, as the local op does;
  `Rename` uses `RENAME_NOREPLACE`; `Copy` is recursive, copies links as links, never overwrites;
  `Delete` is permanent and recursive.
- PTY: `rustix::pty` (`openpt`, `grantpt`, `unlockpt`, `ptsname`) with `std::process::Command` and
  `pre_exec` (`setsid`, `TIOCSCTTY`). `Program::Shell` is the user's login shell from the passwd
  entry, started as a login shell. `Program::Exec.program` is a bare name found on the server's
  PATH (absolute entries only) or an absolute path. Environment: the helper's own environment,
  `TERM=xterm-256color`, and from the client only names on a fixed allow-list
  (`COLORTERM`, `LANG`, `LC_*`, `VR_IDE`). (SEC-R?: env policy)
- Process cleanup: every PTY child is a session and group leader and is tracked. On close of a
  PTY, on `Shutdown` or at the end of the detach timer: SIGHUP → 5 s → SIGTERM → 3 s → SIGKILL to
  the group, then a sweep of adopted descendants (subreaper) with SIGKILL. (SEC-R?: process cleanup)
- Search: `vr_search::search_roots` on the resolved roots, mapped to `SearchBatch`. File list: the
  vr-fs file index walker. Watch: `vr_core::watch::Watcher`, events mapped to `(root, rel)`, at
  most 4096 watched directories, `Rescan` on overflow.
- Git: `vr_git::LocalRunner` (the hardened runner used locally today). The first argument must be
  in `vr_git::READ_COMMANDS`. `cwd` must be a root, beneath one, or an ancestor of one (parent
  repository). `GitProbe` returns metadata, and the text of a file only when it is named `HEAD`
  (≤ 256 bytes). (SEC-R?: git allow-list)
- Detach / resume (Q1 default): on stdin EOF, SIGHUP, or 45 s without a frame the server is
  Detached. It cancels every non-PTY stream, keeps PTYs with a 1 MiB output ring each (then stops
  reading that PTY), binds `<install dir>/run/<session>.sock` (0600 in the 0700 dir), and starts a
  60 s timer. `vr-server --stdio --resume <session>` connects to the socket, checks
  `SO_PEERCRED` uid, writes the start marker and then only copies bytes both ways. The old helper
  reads `Hello { resume }` over it, compares `secret` in constant time (5 wrong tries close the
  socket), answers `Welcome { resumed: true }` and replays each PTY from the client's offset, or
  sends `PtyGap`. No socket → the new process serves as a fresh helper (`resumed: false`). Timer
  end → cleanup ladder, socket removed, exit. (SEC-R?: resume socket)
- Refuses to serve as uid 0 unless started with `--allow-root` (the client passes it only after
  the user confirmed). No log file by default; `VR_SERVER_LOG=1` writes event names and sizes to a
  0600 file in the version dir, capped at 1 MiB.

### vr-remote (client)
    pub struct SshEndpoint { pub ssh: PathBuf, pub target: Vec<OsString>, pub path_env: OsString,
                             pub env_remove: Vec<OsString>, pub cwd: PathBuf }
    // `target` is built by vr-ide from its one validator (`ssh::Target`); vr-remote parses no user text.

    pub enum Step { Probing, Uploading { sent: u64, total: u64 }, Starting, Ready }
    pub enum ConnectError { NoHelperBuild, HelperFileMismatch, Unsupported { os, arch }, NoExec { dir },
        BadDir { dir, why }, NoHasher, NoSpace { dir }, HashMismatch, StartGarbage, Proto { server },
        AuthNeeded, MasterGone, Cancelled, Timeout(Step), Ssh { code, tail } }

    impl ControlMaster {
        pub fn plan(state_dir: &Path, runtime_dir: Option<&Path>, user_control_path: bool) -> Result<Self, ConnectError>;
        pub fn login_argv(&self, ep: &SshEndpoint) -> Vec<OsString>;   // run by vr-ide in a visible terminal
        pub fn check(&self, ep: &SshEndpoint) -> bool;                 // `ssh -O check`, off the UI thread
        pub fn close(&self, ep: &SshEndpoint);                         // `ssh -O exit` when owned; removes the socket
    }
    pub fn connect(ep: &SshEndpoint, cm: &ControlMaster, opts: ConnectOptions,
                   progress: Sender<Step>, cancel: Arc<AtomicBool>) -> Result<Remote, ConnectError>;

    impl Remote {                      // cheap to clone; each method lives in its own file
        pub fn info(&self) -> &HostInfo;                 // user, host, home, shell, git, install id
        pub fn state(&self) -> LinkState;                // Connected | Stalled | Reconnecting{n} | LoginNeeded | Failed(why) | Closed
        pub fn events(&self) -> Receiver<RemoteEvent>;   // StateChanged, Resumed{ptys}, Fresh, FilesChanged(Vec<PathBuf>)
        pub fn fs(&self) -> Arc<dyn WorkspaceFs>;
        pub fn open_root(&self, path: &Path) -> Result<PathBuf, RemoteError>;
        pub fn browse(&self, dir: &Path, hidden: bool) -> Result<Vec<(OsString, bool)>, RemoteError>;
        pub fn spawn_pty(&self, req: PtyRequest) -> Result<vr_term::PtyLink, RemoteError>;
        pub fn which(&self, names: &[&str]) -> Vec<Option<PathBuf>>;
        pub fn git_exec(&self) -> Arc<dyn vr_git::GitExec>;
        pub fn search(&self, roots: &[PathBuf], q: &vr_search::Query, cancel: Arc<AtomicBool>, tx: Sender<SearchMsg>);
        pub fn file_list(&self, roots: Vec<(PathBuf, String)>, tx: Sender<vr_fs::IndexMsg>);
        pub fn retry(&self); pub fn shutdown(&self, kill: bool);
    }

- ssh commands. vr-ide's own options always come first; nothing is added after the target words.
  - Login (visible terminal): `ssh -o ControlMaster=auto -o ControlPath=<p> -o ControlPersist=no -N <target>`.
  - Channel: `ssh -o ControlPath=<p> -o ControlMaster=no -o BatchMode=yes -T <target> -- exec sh -c '<SCRIPT>' vr-ide <args…>`.
  - When the user's config sets `ControlPath` (read from `ssh -G`), no `ControlPath` option is
    passed, the login uses `-o ControlMaster=auto -N`, and `close` only ends vr-ide's own ssh.
  - Never added: `-A`, `-X`, forwards, `StrictHostKeyChecking`. A notice is shown when
    `ssh -G` reports `forwardagent yes`. (SEC-R?: ssh options)
- Remote scripts: three constants `PROBE`, `UPLOAD`, `LAUNCH`. Each is one line of POSIX sh, ASCII,
  with no `'`, `!`, backslash or newline, so it survives fish and csh login shells. Arguments are
  positional and must match `[A-Za-z0-9._/=+-]{1,256}`. A unit test asserts both rules. Every
  answer line starts with the nonce; other output is ignored.
  - `PROBE <dir> <verid> <sha> <nonce>` → `<nonce> os=… arch=… state=ok|missing|mismatch|badperm hasher=sha256sum|shasum|openssl|none`.
  - `UPLOAD <dir> <verid> <sha> <size> <nonce>`, binary on stdin: umask 077; base dir and version
    dir made with `mkdir` (refused when a link, not owned, or writable by group/other); temp file
    `.tmp.<pid>.<nonce>` with noclobber; size and sha256 checked; `chmod 0500`; `mv` into place
    (an existing valid target is kept); a trap removes the temp file.
  - `LAUNCH <dir> <verid> <sha> <nonce> [resume=<session>] [root=1]`: permission and checksum check
    again, then `exec` of the helper in the same shell.
  - Exit codes 40 missing, 41 mismatch, 42 bad permissions, 43 unsupported, 44 no hasher,
    45 no space, 126 noexec.
  - The install dir setting `remote.install_dir` (vr-config) must be absolute or home-relative,
    match the same character set, and not lie under `/tmp`, `/var/tmp` or `/dev/shm`. (SEC-R?: install)
- Local helper: looked up at `<exe dir>/../share/vr-ide/server/<triple>/vr-server`, then
  `<exe dir>/server/<triple>/vr-server`; in debug builds also `<workspace>/dist/server/…`. Its
  sha256 must equal the hash compiled in, else `HelperFileMismatch`.
- Session: one demux thread and one writer thread. The client treats the server as untrusted:
  frame and string bounds, no local file access by a server-supplied path, no local command.
  Ping every 5 s; 15 s without any frame → `Stalled`, the ssh channel is killed. In any state
  other than `Connected` every call fails at once with `RemoteError::Disconnected`.
- Supervisor: `Connected → Stalled → Reconnecting{n}` with backoff 1, 2, 4, 8, 15, 30 s (20 tries
  or 10 minutes). Each try: `cm.check`; master gone → `LoginNeeded` (vr-ide opens the login tab
  once); else `LAUNCH … resume=<session>`. `Welcome.install_id` must equal the first one, else
  `Failed(DifferentServer)` and nothing more is sent. After `Welcome`: re-open roots, re-arm
  watches, re-check every open file's token (`FilesChanged`), re-send a save whose answer was
  lost (same `save_id`, same bytes), emit `Resumed` or `Fresh`.
- testkit (feature `testkit`): `testkit::remote(dir) -> (Remote, ServerHandle)` runs
  `vr_server::serve` on a thread over a pipe pair; `ServerHandle::{cut(), heal(), kill()}`
  simulate a drop. `tests/bin/fake-ssh` is a shell shim that runs the remote command locally with
  `HOME` set to a temp dir (and can print a banner first).

### WorkspaceFs (vr-fs `place.rs`)
    pub enum PlaceKind { Local, Remote }
    pub enum SaveHow<'a> { Checked, OverwriteSeen(&'a Seen), As(&'a Path), AsSeen(&'a Path, &'a Seen) }
    pub struct Seen(..);                         // opaque: a local DiskVersion or a remote Token
    pub trait WorkspaceFs: Send + Sync {
        fn kind(&self) -> PlaceKind;
        fn open_doc(&self, path: &Path, max_highlight: u64, allow_outside: bool) -> Result<Document, DocError>;
        fn save_doc(&self, doc: &mut Document, how: SaveHow<'_>) -> Result<Saved, DocError>;
        fn seen(&self, path: &Path) -> Result<Seen, DocError>;
        fn reload_doc(&self, doc: &mut Document) -> Result<(), DocError>;
        fn check_doc(&self, doc: &mut Document) -> DiskState;
        fn children(&self, dir: &Path, hidden: bool, ignored: bool) -> io::Result<Vec<Node>>;
        fn is_dir(&self, p: &Path) -> bool;
        fn create_file(&self, p: &Path) -> Result<(), FsOpError>;
        fn create_dir(&self, p: &Path) -> Result<(), FsOpError>;
        fn rename(&self, from: &Path, to: &Path) -> Result<(), FsOpError>;
        fn copy(&self, from: &Path, to: &Path) -> Result<(), FsOpError>;
        fn move_to(&self, from: &Path, dest_dir: &Path) -> Result<PathBuf, FsOpError>;
        fn delete(&self, paths: &[PathBuf]) -> BatchResult;   // Local: trash. Remote: permanent, caller asked first.
        fn watcher(&self, tx: Sender<FsEvent>) -> Result<Box<dyn WatchSet>, WatchError>;
    }
    pub trait WatchSet: Send { watch, unwatch, watch_dir, unwatch_dir, watch_dirs, unwatch_dirs, own_writes }

- `LocalFs` delegates one-to-one to `Document::open/save/…`, `Tree::children`, `vr_fs::ops::*`,
  the `Trash` trait and `vr_core::watch::Watcher`. No logic moves.
- New `DocError` variants: `NotLocal`, `Disconnected`, `OutsideRoot(PathBuf)`,
  `Pending` (answer not in yet). `children` returns `io::ErrorKind::WouldBlock` for "reading…".
- `RemoteFs`: `children` answers from a cache or waits at most 300 ms, then returns `WouldBlock`
  and sends a synthetic `FsEvent::Modified(dir)` when the listing arrives. Open, save, reload and
  the file operations are blocking calls with a deadline (10 s + 1 s per MiB); vr-ide runs them
  through a job (below). Tokens are kept per path inside `RemoteFs`; own saves are recorded so the
  watcher does not echo them.
- Injection: `App.place: Place` with `enum Place { Local(Arc<LocalFs>), Remote(RemotePlace) }`,
  `App::fs() -> Arc<dyn WorkspaceFs>`, `App::remote() -> Option<&Remote>`. Call sites that switch
  to `app.fs()`: `app.rs` (open_path :753, watcher :563/:662/:765/:821, check_disk :1738/:1757,
  file index :1839), `commands/file.rs` (:76, :465, :466, :639, :675), `commands/explorer.rs`
  (:208, :301, :1036, :1038, :1139, :1291, :1469 and delete), `workspace.rs` (`Root::missing`),
  `git.rs` (watcher :729, discovery :549), `commands/search.rs` (:556), `commands/terminal.rs`
  (`spawn_sized` :1026, the one spawn point of every terminal child), `ai/mod.rs` (tool lookup).
- Jobs: `App::run_place_job(what, work)` generalises `run_ws_job` (`app_workspace.rs:67`): the
  work runs on a thread, the UI waits `JOB_WAIT` (300 ms), and a later answer is applied in the
  tick (held while a dialog is open). Used only when `place` is remote; a local window calls
  `LocalFs` directly as today. A save job marks the document saved at the revision that was sent
  (`Document::mark_saved_at`), so typing during a save is kept as modified.

### vr-core additions
    impl Document {
        pub fn from_bytes(path: &Path, bytes: Vec<u8>, max_highlight: u64) -> Result<Document, DocError>;  // Backing::External
        pub fn to_bytes(&self) -> Vec<u8>;                 // BOM + text, as save writes them
        pub fn mark_saved_at(&mut self, revision: u64);    // saved point + undo group break + InSync
        pub fn set_disk_state(&mut self, s: DiskState);
        pub fn backing(&self) -> Backing;                  // LocalDisk | External
    }
    // With Backing::External, save / save_overwrite / save_overwrite_seen / save_as / save_as_seen /
    // reload / check_disk / disk_version return DocError::NotLocal and touch no file.
    pub mod fence {
        pub fn arm(allowed: Vec<PathBuf>);                 // once, when the window turns remote
        pub fn disarm();
        pub fn armed() -> bool;
        pub fn check(path: &Path) -> io::Result<()>;       // Err(Unsupported, "remote path used on the local disk")
    }

### vr-term and vr-git seams
    pub trait PtyControl: Send + Sync {
        fn resize(&self, cols: u16, rows: u16, px_w: u16, px_h: u16) -> Result<(), TermError>;
        fn signal(&self, sig: PtySignal) -> bool;                      // Hup | Kill; false once exited
        fn foreground(&self) -> Option<Foreground>;                    // { shell: bool, pgid: u32 }, last known
        fn pid(&self) -> Option<u32>;
        fn wait(&self, timeout: Duration) -> Option<TermStatus>;
    }
    pub struct PtyLink { pub output: OwnedFd, pub input: OwnedFd, pub control: Arc<dyn PtyControl> }
    pub struct AttachOptions { pub cols: u16, pub rows: u16, pub scrollback: usize }
    impl Terminal { pub fn attach(opts: AttachOptions, extras: SpawnExtras, link: PtyLink, notify: Notify) -> Result<Terminal, TermError>; }

`attach` reuses `read_loop` / `write_loop` on the two pipe fds (they already work on `OwnedFd`).
The waiter thread calls `control.wait`; `kill`, `hang_up`, `resize*`, `shell_in_foreground`,
`foreground_pgid` and `pid` go to `control`. The emulator, marker scan, attention scan and the
alt-screen copy of T3 are unchanged.

    pub trait GitExec: Send + Sync {
        fn run(&self, cwd: &Path, args: &[&OsStr], stdin: Option<&[u8]>, lim: &Limits) -> Result<Output>;
        fn probe(&self, paths: &[&Path]) -> Vec<Option<PathProbe>>;
        fn canonicalize(&self, p: &Path) -> Option<PathBuf>;
        fn shutdown(&self);
    }
    // Options.exec: Option<Arc<dyn GitExec>>; None = today's local runner.
    pub struct LocalRunner;                  // today's `Git`, exported for the server
    pub const READ_COMMANDS: &[&str];        // every subcommand vr-git issues

`Git::run` calls `exec.run` when set. `repo.rs:63` and `worker.rs:216/:230` use `probe`.

## Decisions
| Decision | Options | Choice | Why |
|---|---|---|---|
| Client crate | code inside vr-ide; new `vr-remote` | `vr-remote` | its own compile unit, so client core work runs beside vr-ide tasks; UI-free and testable in-process |
| Where the trait lives | vr-ide; vr-core; vr-fs | vr-fs (`place.rs`), vr-fs gains a vr-core dependency | below both vr-remote and vr-ide; holds `Node`, ops and trash already; no cycle |
| Trait level | byte-level (read/write); document-level | document-level | `LocalFs` is pure delegation, so the local save rules (D64, D89, racy stamps, own writes) are not re-implemented |
| Remote save on the server | reuse vr-core `write_atomic`; new fd-based code | new fd-based code | `write_atomic` works on paths; using it after a beneath-root check would reopen the path race (BASE-16: nothing fits) |
| Encoding | serde_json lines; postcard | postcard 1.x stable inside length-prefixed frames | compact, serde, binary-safe for paths and PTY bytes; contract pinned by golden-bytes tests |
| Runtime model | async (tokio); threads + mpsc | threads | the whole project is thread-based; no new runtime |
| Server PTY | portable-pty; rustix | rustix pty + `Command` | keeps the helper pure Rust for static musl; the helper needs no emulator |
| Server search / watch / git / listing | new code; reuse | reuse `vr_search::search_roots`, `vr_core::watch::Watcher`, `vr_git::LocalRunner`, `vr_fs::Tree`, file index walker | same results and the same hardening as local |
| Git forwarding | per-request RPC types; forward `Git::run` | forward `Git::run` | one choke point exists already; the server limits it to `READ_COMMANDS` |
| Remote terminals | `ssh -tt` per tab; PTY channel in the helper | helper PTY channel | no shell strings, one cleanup owner, resume possible, same credit rule for all |
| ControlMaster path | per host (shared by windows); per window | per window (`cm/<pid>-<rand>`) | clear ownership: closing one window never cuts another; cost is one login per window |
| Version directory name | crate version; version + hash | `<version>-<hash12>` | "same version" then always means "same bytes" (A8), also for dev builds |
| Server hash check | helper checks itself; external tool | `sha256sum` → `shasum -a 256` → `openssl dgst`, else refuse | an unverified binary must not vouch for itself |
| Hash baking | embed binaries; manifest + build.rs | manifest read by `vr-remote/build.rs`; binaries beside the app (D19) | small editor binary; a build without helpers still compiles and says so on connect |
| Terminals across a drop | kill at EOF; lazy resume socket; daemon | lazy resume socket (Q1 default) | the only way D19's "quick reconnect keeps terminals" can be true; no daemon outlives 60 s |
| Slow remote calls | block the UI with a deadline; jobs | jobs for open/save/ops; 300 ms budget for listings | project rule: no blocking I/O on the UI thread |
| Missed local path | review only; command guard; guard + fence + source audit | all three (below) | this is the main risk of the phased option |
| Go-to-file | refuse in phase 1; server file list | server file list | `FileIndex::from_paths` exists, so the cost is small and the feature is core |
| Delete | trash on server; permanent with a question | permanent with a question (Q2) | no trash convention to rely on over ssh |
| Tests | localhost sshd by default; in-process + opt-in sshd | in-process server + real helper child + fake ssh; one opt-in sshd test | no sshd is installed here and installing one needs sudo |

## Blocking local paths in a remote window (main risk)
Four layers; the first three are structural.
1. **Document backing.** A remote document is `Backing::External`; every local disk method on it
   returns `DocError::NotLocal`. A forgotten `doc.save()` cannot write.
2. **Process fence.** One window is one process. When the window turns remote,
   `vr_core::fence::arm(allowed)` is called with vr-ide's own config, state and cache directories.
   The local I/O entry points of the lower crates call `fence::check(path)` first and refuse
   paths outside the allowed set: `Document` load and write, `Watcher::watch*`, `vr_fs::ops::*`,
   `Tree::children`, `FileIndex::build*`, the vr-search walk and replace, the local git spawn
   (`cwd`), `Terminal::spawn_with` (`cwd`). In a local window the check is one atomic load.
3. **Command guard.** `CommandSpec` and `SlashCommand` get `place: Where`
   (`Any | RemoteOk | LocalOnly(&'static str)`). `App::run_command` (`app.rs:1312`) and the slash
   runner (`commands/slash.rs:958`) are the only dispatchers; they refuse `LocalOnly` in a remote
   window with "<feature> is not available in an SSH workspace yet". A test fails when a spec has
   no explicit value.
   - `LocalOnly` in phase 1: `search.replace_project`, `explorer.replace_folder`, `ai.changes`,
     `ai.keep`, `ai.revert`, `workspace.save_as`, `ssh.connect` (plain tab), `/config`, `/keymap`,
     `/keys` (they open local files), `/recent`, the AI account, usage and login actions.
   - Path completion returns nothing in a remote window; recent files are not recorded; the
     welcome CPU/RAM block is hidden.
4. **Source audit (ratchet).** A vr-ide test scans non-test sources for `std::fs`, `fs::`,
   `File::`, `OpenOptions`, `read_dir`, `canonicalize`, `metadata(`, `.is_dir()`, `.is_file()`,
   `.exists()`, `Command::new`, `Document::open`, `Tree::new`, `Watcher::new`, `Terminal::spawn`,
   `search_roots`, `Repo::discover`, `vr_fs::ops::`. A hit is allowed only in a file on the
   `LOCAL_STATE` list (cli, main, desktop, config_reload, recovery, session, theme, ai/accounts,
   ai/login, ai/usage, ai/limits, ai/history, ssh/*, monitor, place.rs) or on a line marked
   `// place: local-state`, `// place: fenced` or `// place: guarded`. R20 adds it with per-file
   baseline counts (it may only go down); R30 switches it to strict.

Guard tests:
- **Command sweep** (R20 skeleton, completed in R30): a remote window on the testkit with the
  fence in trap mode (test builds panic on a violation); every registered command and slash
  command runs with representative arguments, plus the explorer operations and a save. Asserted:
  no fence violation, every `LocalOnly` command produced its notice, the server directory holds
  the expected changes.
- **Decoy test**: the document-level and vr-fs-level entry points are called directly with a
  path beneath the remote root while the fence is armed; all refuse and a decoy file is unchanged.
- Limit, stated plainly: a direct `std::fs` call in vr-ide that does not pass a fenced entry
  point is caught by the audit, not at run time. That is why the audit ends strict.

## Test strategy
- Unit, per crate: codec (random and truncated bytes never panic; bounds; golden bytes for every
  message), path resolution (traversal, links, magic links, races through a hook), save CAS
  (conflict, identical bytes, torn transfer, mode kept), scripts (character rules; run through
  the fake ssh under `dash`, and `busybox sh` when present), argv builders (golden lists),
  supervisor (state table on a manual clock).
- In-process integration: the `vr-fs` conformance suite (feature `test-util`) runs against
  `LocalFs` and against `RemoteFs` on the testkit, so both give the same results for the same
  operations. vr-ide tests use `App` + testkit with ratatui `TestBackend` snapshots.
- Real helper process (R30, `crates/vr-remote/tests/e2e_*.rs`, built helper located through a
  small test helper): client ↔ helper over pipes and through the fake ssh. Covered: banner before
  the marker, install into a temp HOME (fresh, reuse, mismatch, bad permissions, concurrent),
  kill of the channel in the middle of a save (old file intact), re-sent save, resume within the
  window and after it, no process left (`/proc` scan as in `vr-term/tests/common`), heartbeat
  loss.
- Opt-in: one `#[ignore]` test using a real unprivileged `sshd` on 127.0.0.1 (temp host key,
  `authorized_keys`, high port) when `VR_IDE_TEST_SSHD` names an sshd binary: ControlMaster login
  through a PTY, install, kill of the master, re-login. Not part of the guard.
- QC walk on the real build (window and `--tui`) with the fake ssh, reusing
  `qa-artifacts/T3/tui_drive.py`.

## Build strategy for the helper
- `scripts/build-server.sh`: `cargo zigbuild --release -p vr-server` for
  `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` (run through `run-heavy.sh` by the
  team), strip, copy to `dist/server/<triple>/vr-server`, write `dist/server/manifest.toml` with
  sha256 and size. `--check` verifies an existing `dist` against its manifest. `dist/` is ignored
  by git.
- `crates/vr-remote/build.rs` reads `$VR_SERVER_MANIFEST` or `dist/server/manifest.toml`
  (`rerun-if-changed`, `rerun-if-env-changed`) and generates `SERVER_BUILDS`. No manifest → an
  empty table and `ConnectError::NoHelperBuild` at connect time.
- `scripts/install.sh`: runs the build script, `cargo install --path crates/vr-ide`, then copies
  the helpers to `<cargo root>/share/vr-ide/server/<triple>/`.
- Order for a release: helper first, then the app. R4 proves the musl build early on the
  skeleton with every dependency linked; R30 repeats it on the full helper.
- Shared build step: only R4 and R30 run the cross build; other tasks use the in-process server.

## Toolchain (new crates)
| Tool | Version | Checked via | Date |
|---|---|---|---|
| rustup stable | as project profile | profile | 2026-11-24 |
| musl targets x86_64 + aarch64 | installed | `rustup target list --installed` | 2026-11-28 |
| zig, cargo-zigbuild | installed (`~/.local/bin/zig`, `~/.cargo/bin/cargo-zigbuild`) | `which` | 2026-11-28 |
| postcard | 1.2.0 (stable; 2.0.0-rc.1 exists and is not used) | research; R1 confirms with `cargo info` | 2026-11-28 |
| sha2 | 0.11.2 (fallback 0.10.9, already in `Cargo.lock`) | `cargo search` | 2026-11-28 |
| rustix | 1.1.6 (workspace), features `pty`, `termios`, `process`, `fs`, `net` for the helper | `Cargo.toml` | 2026-11-28 |

R1 checks BASE-8 (published at least 14 days ago) for postcard and sha2 and reports before adding.

## Reuse list (BASE-16)
- `crates/vr-ide/src/ssh/mod.rs`: `Target::parse` (the one validator), `find_in_path`, `child_path`, `probe` (`ssh -G` with deadline), `Nonce`.
- `crates/vr-ide/src/ssh/config.rs` `hosts`; `ssh/recent.rs` (pattern for the 0600 `remote-recent` file).
- `crates/vr-ide/src/commands/ssh.rs`: `session_path`, `withheld_env`, `rows` / `fit_row` (host list rows), the probe thread pattern.
- `crates/vr-ide/src/commands/terminal.rs`: `spawn_sized` (single spawn point), `without_stray_vars`, `quit_allowed_for`.
- T5 `folder_picker.rs`: `FolderPicker::with_reader` and `ui/folder_picker.rs`, unchanged.
- `crates/vr-ide/src/app_workspace.rs`: `run_ws_job` / `drain_ws_job` (job pattern), `open_workspace` (leave question).
- `crates/vr-ide/src/commands/file.rs`: `prompt_external_change`, `save_doc` outcomes, `discard_and_close`.
- `crates/vr-ide/src/recovery.rs` (0700/0600 recovery copies of unsaved text) and `session.rs` `Keeper`.
- `vr-core`: `watch::Watcher` + `OwnWrites`, `document` decode/encode. `vr-fs`: `Tree`, `ops`, `FileIndex::from_paths`, `FakeTrash`.
- `vr-search::search_roots`; `vr-git` runner, `Limits`, worker.
- `vr-term`: `read_loop` / `write_loop`, `alt.rs` (T3: last screen after exit), `tests/common` (`group_members`, `wait_group_gone`).
- `qa-artifacts/T3/tui_drive.py`, `T10/vt.py` for QC walks.

## Integration points and how tasks stay disjoint
- **Root `Cargo.toml` / `Cargo.lock`, crate manifests:** only R1 edits them. It adds every crate,
  dependency and feature the plan names. A task that finds one missing reports it; the leader adds it.
- **`vr-proto` messages:** written once by R2 from the contract above and then frozen. A change
  is a leader decision and a new golden file.
- **`vr-server` dispatch:** R1 creates one module file per handler task (`fs_read.rs`,
  `fs_write.rs`, `pty.rs`, `procs.rs`, `search.rs`, `watch.rs`, `git.rs`, `detach.rs`) as stubs
  returning `Unsupported`; R5 writes `dispatch.rs` calling them. Handler tasks touch only their file.
- **`vr-remote` facade:** R6 defines `Remote`; each adapter adds its `impl Remote` block in its
  own file (`fs.rs`, `pty.rs`, `git.rs`, `search.rs`, `supervisor.rs`, `ssh/*`). `lib.rs` is
  stubbed by R1.
- **vr-ide hooks:** R20 adds every registration once: `lib.rs` modules, `App.place` and
  `App.remote_ui`, the guard in `run_command` and the slash runner, the `place` value on every
  command table, `remote::tick` in `App::tick`, the `ui/mod.rs` call to `remote_view::render`, and
  stub files `commands/remote.rs`, `remote/{connect,lifecycle}.rs`, `ui/remote_view.rs`,
  `ssh/remote_recent.rs`. Later vr-ide tasks fill their own files.
- **`app.rs`** is edited in order by R20 → R22 → R23 → R29 (dependencies on the board).
- **Compile units and trees:** tasks of different crates run in the main tree. Two tasks in the
  same crate at once (vr-server R10–R13; vr-remote R14 and R17–R19; vr-ide R22/R24/R26/R27/R28)
  each get their own worktree, as T3 and T5 do today, with the disjoint file lists of the board.
- **Current run:** every vr-ide task waits until T1, T5, T2, T6 and T7 are committed (they edit
  `app.rs`, the welcome screen, `commands/*`, `ai/mod.rs`, `ui/ai_view.rs`). R7 waits for T3's
  commit (`vr-term/src/terminal.rs`, `alt.rs`). vr-proto, vr-server, vr-remote, vr-core, vr-fs
  and vr-git tasks can start now.
- **Snapshots:** each task writes only snapshot files of its own test module.

## Risks & mitigation
See section D of the planner report.
```

---

# C. Task board rows (append to `02_tasks.md`)

`BASE` and `COST` apply to every row. SEC-R? marks where a threat-model requirement will attach, with the component in brackets. Sizes: S about 20 min, M about 45 min, L about 90 min, each including review and QC.

| ID | Task | Owner | Depends on | Tags | Rules | Files | Verify with | Size | Model | Status | Rounds |
|---|---|---|---|---|---|---|---|---|---|---|---|
| R1 | Setup: crates `vr-proto`, `vr-server`, `vr-remote` with stub modules; all workspace deps and features; vr-fs → vr-core dep; vr-ide deps | be | — | — | TOOL, AC-R21 | `Cargo.toml`, `Cargo.lock`, `crates/vr-proto/{Cargo.toml,src/lib.rs}`, `crates/vr-server/{Cargo.toml,src/main.rs,src/lib.rs,src/{dispatch,fs_read,fs_write,pty,procs,search,watch,git,detach}.rs}`, `crates/vr-remote/{Cargo.toml,build.rs,src/lib.rs,src/{builds,transport,session,remote,fs,pty,git,search,supervisor,testkit}.rs,src/ssh/mod.rs}`, `crates/vr-fs/Cargo.toml`, `crates/vr-ide/Cargo.toml`, `.gitignore` | `cargo build --workspace`; guard | S | sonnet (mechanical scaffolding; note the reason) | todo | 0 |
| R2 | vr-proto: frame codec, limits, start marker, every message of the contract, golden-bytes and hostile-input tests | be | R1 | security | AC-R22, SEC-R? [frame decoder, bounds] | `crates/vr-proto/src/{lib,frame,msg,limits,marker}.rs`, `crates/vr-proto/tests/{codec,golden}.rs`, `crates/vr-proto/tests/golden/*` | `cargo test -p vr-proto`; clippy `-p vr-proto` | M | opus | todo | 0 |
| R3 | vr-core: `Document` byte API, `Backing::External` refusing local disk methods, `fence` module + checks in document and watch | fe | — | security | AC-R7, AC-R17, SEC-R? [local-disk guard] | `crates/vr-core/src/{document.rs,fence.rs,watch.rs,lib.rs}` + tests in those files | `cargo test -p vr-core document:: fence::`; clippy `-p vr-core` | M | opus | todo | 0 |
| R4 | Helper build: `build-server.sh` (both musl triples, manifest), `install.sh`, hash table from `build.rs`, local helper lookup + hash check; early musl proof on the skeleton | be | R1 | security | TOOL, AC-R21, SEC-R? [helper integrity, local side] | `scripts/build-server.sh`, `scripts/install.sh`, `crates/vr-remote/build.rs`, `crates/vr-remote/src/builds.rs` | `$TEAM_BIN/run-heavy.sh scripts/build-server.sh`; `scripts/build-server.sh --check`; `cargo test -p vr-remote builds::` | M | opus | todo | 0 |
| R5 | vr-server core: `serve` loop, marker, Hello/Welcome, install id, writer with two queues, cancel, limits, heartbeat, hardening in `main`, root refusal, `Shutdown` | be | R2 | security | AC-R3, AC-R22, SEC-R? [helper hardening, limits, logging] | `crates/vr-server/src/{main,lib,conn,dispatch,limits,hello}.rs`, `crates/vr-server/tests/conn.rs` | `cargo test -p vr-server conn`; clippy `-p vr-server` | L | opus | todo | 0 |
| R6 | vr-remote core: `Transport`, pipe transport, `Session` (demux, requests, streams, deadlines, cancel, credit, heartbeat, states), `Remote` facade, `RemoteError`, testkit over the in-process server | fe | R2, R4 (same crate) | security | AC-R13, AC-R22, SEC-R? [untrusted server input] | `crates/vr-remote/src/{lib,transport,session,remote,error,testkit}.rs`, `crates/vr-remote/tests/session.rs` | `cargo test -p vr-remote session`; clippy `-p vr-remote` | L | opus | todo | 0 |
| R7 | vr-term: `Terminal::attach` with `PtyLink` / `PtyControl`; shared loops; fence check on spawn cwd | fe | R3, T3 committed | — | AC-R9, AC-R15 | `crates/vr-term/src/{terminal.rs,lib.rs,link.rs}`, `crates/vr-term/tests/attach.rs` | `cargo test -p vr-term attach`; `cargo test -p vr-term` (related); clippy `-p vr-term` | M | opus | todo | 0 |
| R8 | vr-fs: `WorkspaceFs`, `WatchSet`, `Seen`, `LocalFs` (delegation only), conformance suite (feature `test-util`), fence checks in vr-fs and vr-search | fe | R1, R3 | security | AC-R6, AC-R7, AC-R17 | `crates/vr-fs/src/{place.rs,lib.rs,ops.rs,tree.rs,file_index.rs,conformance.rs}`, `crates/vr-fs/tests/place.rs`, `crates/vr-search/src/{project.rs,replace.rs}` (one check each) | `cargo test -p vr-fs place`; `cargo test -p vr-search project::`; clippy both | M | opus | todo | 0 |
| R9 | vr-git: `GitExec` seam, `Options.exec`, exported `LocalRunner`, `READ_COMMANDS`, `probe` at the three fs touch points, fence on local spawn | fe | R3 | security | AC-R12, SEC-R? [git allow-list] | `crates/vr-git/src/{cmd.rs,repo.rs,worker.rs,lib.rs,exec.rs}` + tests | `cargo test -p vr-git`; clippy `-p vr-git` | L | opus | todo | 0 |
| R10 | Server fs, read side: roots, beneath-root resolution with fallback, symlink policy, `Browse`, `List`, `Stat`, `Hash`, `Read` | be | R5 | security | AC-R5, AC-R6, AC-R7, AC-R22, SEC-R? [path resolution, symlinks, file types and sizes] | `crates/vr-server/src/{fs_read.rs,resolve.rs,token.rs}`, `crates/vr-server/tests/fs_read.rs` | `cargo test -p vr-server fs_read resolve` | L | opus | todo | 0 |
| R11 | Server PTY + process cleanup: open, input, output with credit, resize, signal, foreground events, exit, env allow-list, `Which`, kill ladder, subreaper sweep, caps | be | R5 | security | AC-R9, AC-R10, AC-R16, SEC-R? [process cleanup, env policy, resource caps] | `crates/vr-server/src/{pty.rs,procs.rs}`, `crates/vr-server/tests/pty.rs` | `cargo test -p vr-server pty procs` | L | opus | todo | 0 |
| R12 | Server search, file list and watch | be | R5 | — | ABUSE, AC-R6, AC-R11 | `crates/vr-server/src/{search.rs,watch.rs}`, `crates/vr-server/tests/{search,watch}.rs` | `cargo test -p vr-server search watch` | M | opus | todo | 0 |
| R13 | Server git: `GitRun` through `LocalRunner`, command allow-list, cwd rule, `GitProbe`, `NoGit` | be | R5, R9 | security | AC-R12, SEC-R? [git allow-list, cwd rule] | `crates/vr-server/src/git.rs`, `crates/vr-server/tests/git.rs` | `cargo test -p vr-server git` | M | opus | todo | 0 |
| R14 | Client ssh bootstrap: endpoint argv, ControlMaster plan/check/close, fixed scripts + argument rules, probe/upload/launch state machine with progress and cancel, process transport, fake ssh shim | fe | R6, R4 | security | AC-R2, AC-R3, AC-R4, AC-R16, AC-R19, SEC-R? [install, ControlMaster, ssh options, remote scripts] | `crates/vr-remote/src/ssh/{mod,argv,control,scripts,install,process}.rs`, `crates/vr-remote/tests/install.rs`, `crates/vr-remote/tests/bin/fake-ssh` | `cargo test -p vr-remote ssh:: install` | L | opus | todo | 0 |
| R15 | Server fs, write side: `Write` compare-and-swap (temp, verify, lock, re-check, rename, fsync), identical-bytes rule, `Create`, `Rename`, `Copy`, `Delete` | be | R10 | security | AC-R6, AC-R7, AC-R8, AC-R14, SEC-R? [save CAS, atomic write, ops beneath root] | `crates/vr-server/src/fs_write.rs`, `crates/vr-server/tests/fs_write.rs` | `cargo test -p vr-server fs_write` | L | opus | todo | 0 |
| R16 | Server detach / resume: detached state, PTY rings, resume socket with peer and secret checks, `--resume` pipe mode, 60 s timer, replay / `PtyGap` (only if Q1 = default) | be | R11 | security | AC-R15, AC-R16, SEC-R? [resume socket, session secret] | `crates/vr-server/src/{detach.rs,conn.rs (transport swap hook)}`, `crates/vr-server/tests/detach.rs` | `cargo test -p vr-server detach` | L | opus | todo | 0 |
| R17 | `RemoteFs`: `WorkspaceFs` + `WatchSet` over the session; listing cache with 300 ms budget, tokens, save with `save_id`, own-write suppression, `browse`, `open_root`; passes the vr-fs conformance suite | fe | R6, R3, R8, R10, R15, R12 | security | AC-R6, AC-R7, AC-R8, SEC-R? [client side of save CAS] | `crates/vr-remote/src/{fs.rs,fs_cache.rs,watch.rs}`, `crates/vr-remote/tests/fs_conformance.rs` | `cargo test -p vr-remote fs` | L | opus | todo | 0 |
| R18 | Client PTY: `spawn_pty`, pipe pumps, credit, `PtyControl` impl, `which` | fe | R6, R7, R11 | — | AC-R9, AC-R10 | `crates/vr-remote/src/pty.rs`, `crates/vr-remote/tests/pty.rs` | `cargo test -p vr-remote pty` | M | opus | todo | 0 |
| R19 | Client git, search and file-list adapters (`GitExec` impl, `SearchMsg` and `IndexMsg` mapping) | fe | R6, R9, R12, R13 | — | AC-R11, AC-R12 | `crates/vr-remote/src/{git.rs,search.rs}`, `crates/vr-remote/tests/{git,search}.rs` | `cargo test -p vr-remote git search` | M | opus | todo | 0 |
| R20 | vr-ide place core + guard: `Place`, `App::fs()`, fence arming, `Where` on every command and slash command with the dispatcher guard, completion and recents off when remote, hook registrations and stub files, source audit (baseline), command sweep skeleton | fe | R6, R3, R8, T1/T5/T2/T6/T7 committed | security | AC-R17, AC-R19, SEC-R? [one place per window] | `crates/vr-ide/src/{place.rs,lib.rs,app.rs,event_loop.rs,recent_files.rs,place_guard_tests.rs,place_audit_tests.rs}`, `crates/vr-ide/src/commands/{registry,mod,slash,completion,app,edit,explorer,file,find,nav,palette,search,ssh,tab,terminal,workspace}.rs` (spec tables only), `crates/vr-ide/src/ai/{mod,review}.rs` (spec tables only), `crates/vr-ide/src/ui/mod.rs`, stubs `commands/remote.rs`, `remote/{mod,connect,lifecycle}.rs`, `ui/remote_view.rs`, `ssh/remote_recent.rs` | `cargo test -p vr-ide place_`; `cargo test -p vr-ide slash` (related); clippy `-p vr-ide` | L | opus | todo | 0 |
| R21 | Supervisor: reconnect state machine, backoff, master check, resume / fresh, install-id fence, re-open roots, re-arm watches, token re-check, lost-save resend, events | fe | R14, R17, R18, R16 | security | AC-R13, AC-R14, AC-R15, AC-R18, SEC-R? [reconnect fencing] | `crates/vr-remote/src/{supervisor.rs,resume.rs}`, `crates/vr-remote/tests/reconnect.rs` | `cargo test -p vr-remote supervisor reconnect` | L | opus | todo | 0 |
| R22 | vr-ide explorer, watcher and file index through `fs()`: listing with "reading…", ops, permanent-delete question, missing roots, go-to-file from the server list | fe | R20, R17, R19 | ui | REAL, EASE, AC-R6, AC-R11, AC-R17 | `crates/vr-ide/src/{app.rs (watcher, index),workspace.rs,app_workspace.rs}`, `crates/vr-ide/src/commands/{explorer.rs,explorer_menu.rs,palette.rs}`, `crates/vr-ide/src/ui/explorer.rs`, `crates/vr-ide/src/remote_explorer_tests.rs` + own snapshots | `cargo test -p vr-ide remote_explorer explorer`; clippy | L | opus | todo | 0 |
| R23 | vr-ide open / save / save as / reload / check through `fs()` with place jobs; conflict prompt, link-leaves-workspace prompt, size refusal, "not saved: disconnected", recovery label | fe | R22 | ui, security | REAL, EASE, AC-R7, AC-R8, AC-R13, AC-R14 | `crates/vr-ide/src/{app.rs (open_path, check_disk),place_jobs.rs,recovery.rs}`, `crates/vr-ide/src/commands/{file.rs,dialog.rs}`, `crates/vr-ide/src/remote_file_tests.rs` + own snapshots | `cargo test -p vr-ide remote_file dialog`; clippy | L | opus | todo | 0 |
| R24 | vr-ide terminals and `/run` on server PTYs: place switch in `spawn_sized`, cwd and shell from the host, close and quit counts, "ended: connection lost" row, refuse plain `/ssh` | fe | R20, R18 | ui | REAL, EASE, AC-R9, AC-R15, AC-R19 | `crates/vr-ide/src/commands/terminal.rs`, `crates/vr-ide/src/ui/terminal_view.rs`, `crates/vr-ide/src/remote_terminal_tests.rs` | `cargo test -p vr-ide remote_terminal terminal`; clippy | M | opus | todo | 0 |
| R25 | vr-ide AI sessions on the server: tool lookup with `which`, no account env, start modes New / Continue only, account menu, usage and changes rows say "not available" | fe | R24 | ui, security | ABUSE, REAL, EASE, AC-R10, SEC-R? [credentials stay local] | `crates/vr-ide/src/ai/{mod.rs,spawn.rs,picker.rs}`, `crates/vr-ide/src/ui/ai_view.rs`, `crates/vr-ide/src/remote_ai_tests.rs` | `cargo test -p vr-ide remote_ai ai`; clippy | M | opus | todo | 0 |
| R26 | vr-ide project search on the server (start, stream, cancel, open a hit) | fe | R20, R19 | ui | AC-R11 | `crates/vr-ide/src/commands/search.rs`, `crates/vr-ide/src/remote_search_tests.rs` | `cargo test -p vr-ide remote_search search`; clippy | M | sonnet | todo | 0 |
| R27 | vr-ide git views from the server: `Options.exec`, `.git` watches through `WatchSet`, "git not found on host" notice | fe | R20, R19, R17 | ui | AC-R12 | `crates/vr-ide/src/git.rs`, `crates/vr-ide/src/remote_git_tests.rs` | `cargo test -p vr-ide remote_git git`; clippy | M | opus | todo | 0 |
| R28 | Connect flow: `remote.connect` / `/remote`, host list, login terminal tab, master check, progress popup, remote folder picker, switch of the window, recent remote list, welcome entry "SSH: Connect to Host…" | fe | R20, R14, R17, T5 committed | ui, security | REAL, EASE, AC-R1, AC-R2, AC-R3, AC-R4, AC-R5, AC-R20, SEC-R? [login terminal, recent file, host validation] | `crates/vr-ide/src/commands/remote.rs`, `crates/vr-ide/src/remote/{mod,connect}.rs`, `crates/vr-ide/src/ui/{remote_view.rs,welcome.rs}`, `crates/vr-ide/src/ssh/remote_recent.rs`, `crates/vr-config/defaults/keymap.toml`, `crates/vr-config/src/settings.rs` (`remote.install_dir`), `crates/vr-ide/src/remote_connect_tests.rs` + own snapshots | `cargo test -p vr-ide remote_connect welcome`; `cargo test -p vr-config`; clippy | L | opus | todo | 0 |
| R29 | Status, title and lifecycle: `[SSH: host]` title, status segment for every link state, supervisor events to notices, changed-files notice, login-needed flow, `remote.disconnect` / `remote.retry`, close question with counts, master close, session `[remote]` section | fe | R28, R21, R23, R24 | ui, security | REAL, EASE, AC-R5, AC-R13, AC-R14, AC-R15, AC-R16, AC-R18, AC-R20 | `crates/vr-ide/src/{app.rs (title),session.rs}`, `crates/vr-ide/src/remote/lifecycle.rs`, `crates/vr-ide/src/ui/status_bar.rs`, `crates/vr-ide/src/commands/app.rs`, `crates/vr-ide/src/remote_lifecycle_tests.rs` + own snapshots | `cargo test -p vr-ide remote_lifecycle session`; clippy | L | opus | todo | 0 |
| R30 | End-to-end run: real helper process + fake ssh (install matrix, banner, kill mid-save, resend, resume in and out of the window, no leftover process), opt-in sshd test, full musl build, audit switched to strict, command sweep completed | be | R15–R29 | security | AC-R3, AC-R4, AC-R13–AC-R17, AC-R21, AC-R22, SEC-R? [all, as evidence] | `crates/vr-remote/tests/{e2e_install,e2e_drop,e2e_sshd}.rs`, `crates/vr-remote/tests/common/mod.rs`, `crates/vr-ide/src/{place_guard_tests.rs,place_audit_tests.rs}` | `$TEAM_BIN/run-heavy.sh scripts/build-server.sh`; `cargo test -p vr-remote e2e_`; `cargo test -p vr-ide place_` | L | opus | todo | 0 |
| R31 | Fix what the end-to-end run and the QC walk find (its own task, after R30) | fe | R30 | — | AC-R1…AC-R22 as found | files named by the findings | related tests of the changed files; guard | M | opus | todo | 0 |
| R32 | Docs: README "Remote workspace over SSH", security notes, not-yet-available list, helper build | fe | R29 | docs | AC-R23 | `README.md`, `docs/remote.md` | sonnet reviewer | S | sonnet | todo | 0 |

**Coverage:** AC-R1 R28 · R2 R14, R28 · R3 R5, R14, R28 · R4 R14, R28, R30 · R5 R10, R28, R29 · R6 R10, R15, R17, R22 · R7 R3, R10, R15, R17, R23 · R8 R15, R17, R23 · R9 R7, R11, R18, R24 · R10 R11, R18, R25 · R11 R12, R19, R22, R26 · R12 R9, R13, R19, R27 · R13 R6, R21, R23, R29 · R14 R15, R21, R23, R29 · R15 R16, R21, R24, R29 · R16 R11, R14, R29 · R17 R3, R8, R20, R22, R30 · R18 R21, R29 · R19 R14, R20, R24 · R20 R28, R29 · R21 R1, R4, R30 · R22 R2, R5, R6, R30 · R23 R32.

**Waves (earliest start):**
- Now: R1, R3.
- After R1: R2, R4. After R3: R8 (with R1), R9; R7 once T3 is committed.
- After R2: R5; R6 (after R4, same crate).
- After R5: R10, R11, R12; R13 (with R9). After R6: R14.
- Then: R15 (R10), R16 (R11), R18 (R7, R11), R19 (R9, R12, R13), R20 (R6, R8, current run committed).
- Then: R17 (R15), R21 (R14, R16, R17, R18); vr-ide wave R22, R24, R26, R27, R28 in worktrees.
- Then: R23 (R22), R25 (R24), R29. Last: R30 → R31; R32 beside R30.

**Critical path:** R1 → R2 → R5 → R10 → R15 → R17 → R22 → R23 → R29 → R30 → R31 → sign-off.
That is 20 + 45 + 90 + 90 + 90 + 90 + 90 + 90 + 90 + 90 + 45 = 830 min, about 14 h, plus about 40 min for sign-off and the final review.

**ETA basis:** 2 S + 14 M + 16 L = 40 + 630 + 1440 = 2110 min, about 35 h of agent time. With 5 developers the wall time is bounded by the critical path: about 15 h with no fix rounds, 18–22 h with the usual one round on the security tasks. The wave of R22/R24/R26/R27/R28 is the only point where all five lanes are in one crate (five worktrees). If Q1 is answered "no", R16 goes, R21 becomes M and about 2 h of agent time is saved; the critical path does not change.

---

# D. Risks and open questions

## Risks
| # | Risk | Mitigation in the plan |
|---|---|---|
| 1 | A missed local path writes to the local disk in a remote window | Four layers: `Backing::External`, process fence, command guard, strict source audit, plus the command sweep (R3, R8, R20, R30). Limit: a raw `std::fs` call in vr-ide is caught by the audit only |
| 2 | Lost or doubled save across a drop | Compare-and-swap with tokens, the identical-bytes rule, whole-transfer check before rename; kill-mid-save test in R30 |
| 3 | Tampered or swapped helper on a shared host | 0700 dirs, ownership and link checks, hash from the app, check and `exec` in one shell call (R14); same-uid attacker accepted as in the existing threat models |
| 4 | Orphan processes or agents spending tokens | Group ladder, subreaper sweep, 60 s cap, close question with counts (R11, R16, R29); `/proc` scan test |
| 5 | Login-shell output breaks the stream | Nonce marker, one-line scripts without quotes, tested under dash and with a banner (R2, R14) |
| 6 | Resume socket adds surface | 0600 socket in a 0700 dir, peer uid check, 32-byte secret, 5 tries, gone after 60 s; needs threat-model sign-off (R16) |
| 7 | Static musl build fails on a dependency (`trash`, `notify`, grep crates) | R4 builds the skeleton with all dependencies linked in the first wave; fallback is to drop the `trash` dependency from the helper build with a vr-fs feature |
| 8 | vr-ide wave conflicts with the running T tasks | vr-ide R tasks wait for T1/T5/T2/T6/T7 commits; R20 adds every hook once |
| 9 | UI freezes on a slow link | 300 ms budget, jobs for open/save, fail-fast once stalled |
| 10 | Local regressions from the seams | `LocalFs` is delegation only; `GitExec` and `attach` are additive; the conformance suite runs on `LocalFs` |
| 11 | Remote search differs from local (unsaved buffers are not searched) | Stated in docs; phase 2 |
| 12 | Old helper directories pile up (every dev build has its own id) | Documented; prune is phase 2 (Q12) |
| 13 | logind `KillUserProcesses` kills the detached helper | Falls back to a fresh helper; tabs show "ended: connection lost" |
| 14 | The frozen contract turns out to lack a field | The golden test makes a change visible; a change is a leader decision, not a silent edit |

## Open questions for the user (proposed default each)
- **Q1 — terminals across a drop.** D19's 60 s cannot keep terminals without a way back to the old helper. Default: include the lazy resume socket (R16, AC-R15). Alternative: no socket, terminals and agents end at the drop.
- **Q2 — delete in a remote window.** Default: permanent, after "Delete permanently on host?". Trash on the server is phase 2.
- **Q3 — `--session` after a remote window.** Default: no automatic connection; the welcome screen shows the remote workspace as a recent row.
- **Q4 — AI accounts on the server.** Default: local accounts are not used; the agent uses the server's own login; the account and usage menus say "not available in an SSH workspace".
- **Q5 — local config files in a remote window** (`/config`, `/keymap`, `/keys`). Default: refused with a notice (D11). Alternative: allow local tabs for these files only.
- **Q6 — two windows on one host.** Default: each window has its own master and its own login. Alternative: share one master per host, which means closing one window can cut the other.
- **Q7 — connecting as root.** Default: one confirmation, then allowed, and the status shows `root@host`. Alternative: refuse.
- **Q8 — remote file size limit.** Default: 16 MiB for open and save in phase 1.
- **Q9 — host entry.** Default: only `host`, `user@host`, `user@host:port` and config aliases; extra ssh options go in `~/.ssh/config`.
- **Q10 — user-set `ControlPath`.** Default (my reading of D17): use it, pass `-o ControlMaster=auto` on the login only, never send `-O exit` to it.
- **Q11 — sshd for the opt-in test.** Default: leave it skipped; the end-to-end run uses the real helper process and the fake ssh. Installing `openssh-server` (sudo) would enable it.
- **Q12 — old helper versions on the server.** Default: left in place and documented; the prune command is phase 2.

## Notes for the leader
- The threat model should cover these components, each marked SEC-R? on the board: frame decoder and bounds; helper hardening and logging; install scripts and directory checks; ControlMaster and ssh options; path resolution and symlinks; save CAS; process cleanup and environment policy; git allow-list and cwd rule; resume socket and session secret; reconnect fencing by install id; the local-disk guard; credentials staying local; the login terminal and the recent-remote file.
- If the threat model keeps "no listening socket of any kind", that settles Q1 as "no" without asking the user.
- Phase 2 list: see "Out of scope" in the spec.

### Critical Files for Implementation
- /home/rainy/DEV/vr-ide/crates/vr-core/src/document.rs
- /home/rainy/DEV/vr-ide/crates/vr-ide/src/app.rs
- /home/rainy/DEV/vr-ide/crates/vr-ide/src/commands/terminal.rs
- /home/rainy/DEV/vr-ide/crates/vr-git/src/cmd.rs
- /home/rainy/DEV/vr-ide/crates/vr-ide/src/ssh/mod.rs