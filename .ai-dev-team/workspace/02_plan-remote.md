# Design: remote workspace over SSH — phase 1

Source: planner section B of `02_plan-remote-raw.md`, edited by the proxy review (R-PR, opus reviewer,
D25) for D32–D36 and the threat model `02_threat-model-remote.md`. Changes are listed in
`## Proxy review` at the end; the planner's text is kept where it was right.

## Overview
Three new crates and five small seams. `vr-proto` is the wire contract. `vr-server` is the helper
(static musl binary, stdio only). `vr-remote` is the client: helper lookup and download, ssh
bootstrap, session, adapters, reconnect. The existing crates get one seam each: vr-core (byte-level
`Document`, the remote fence), vr-fs (`WorkspaceFs` trait + `LocalFs`), vr-term (`Terminal::attach`),
vr-git (`GitExec`, the read-command table), and vr-ide (a `Place` on `App`, a command guard table, the
connect UI). In a local window every call goes through `LocalFs`, which only delegates to today's
functions, so local behaviour is unchanged.

UI route: TUI screens are built against `vr-remote`'s testkit (the real server library running
in-process over a pipe pair), then exercised end to end in R30/R35 and the QC walk. No fake web
adapter applies.

## Components (affected / new)
| Component | New / changed | Role |
|---|---|---|
| `crates/vr-proto` | new lib | frames, messages, limits and field bounds, start marker, version |
| `crates/vr-server` | new lib + bin | helper: connection loop, fs, save, PTY, search, watch, git, drop timer |
| `crates/vr-remote` | new lib | helper lookup + download, ssh argv + ControlMaster, install, `Session`, `Remote` facade, `RemoteFs`, PTY/git/search adapters, supervisor, testkit |
| `crates/vr-core` | changed | `Document::from_bytes/to_bytes/mark_saved_at`, `Backing`, `fence` module |
| `crates/vr-fs` | changed | `place.rs`: `WorkspaceFs`, `WatchSet`, `LocalFs`, conformance tests; fence checks |
| `crates/vr-term` | changed | `Terminal::attach(PtyLink)`, `PtyControl`; fence check on spawn cwd |
| `crates/vr-git` | changed | `GitExec` trait, exported `LocalRunner`, `READ_COMMANDS` table + argv validator |
| `crates/vr-search` | changed (one line each) | fence check in the walk and in replace |
| `crates/vr-ide` | changed | `place.rs` + `place_table.rs` guard, fs/terminal/AI/search/git wiring, connect flow, status, session |
| `crates/vr-config` | changed | settings `remote.install_dir`, `remote.helper_download` |
| `scripts/build-server.sh`, `scripts/install.sh` | new | cross build, dev manifest, release files + release manifest, install layout |

## Data model (files on disk)
- Server: `<install dir>/` (default `$HOME/.vr-ide-server`, 0700) holding `<version id>/vr-server`
  (0500) and `install-id` (16 random bytes, 0600, made on first run). No `run/` dir and no socket
  (D32). `version id = <crate version>-<first 12 hex of the helper's sha256>`, so two different helper
  builds never share a directory even while the crate version stays 0.1.0.
- Local state dir: `cm/<pid>-<6 hex>` (control sockets, dir 0700, lstat/owner checked),
  `remote-recent` (0600, at most 20 entries `{host, folders, last_used}`, ignored when others can
  write it, same rules as `ssh-recent`).
- Local cache dir: `<cache dir>/vr-ide/server/<version id>/<triple>/vr-server` (dir 0700, file 0500)
  for a downloaded helper (D34); it is re-hashed before every upload.
- `session.toml`: new optional `[remote] host = "…", folders = […]`; when present, `roots`, open
  tabs, explorer expanded paths, terminal folders and the AI section are written empty (SEC-R9).
- Recovery: remote buffers use the existing 0600/0700 recovery files with the name prefix
  `ssh-<8 hex of sha256(install id)>+` (SEC-R27). Recovery is write-only today (nothing restores
  from it), so no restore path exists to guard.
- App build: `dist/server/<triple>/vr-server` and `dist/server/manifest.toml`
  (`[[build]] triple, sha256, size`) for dev builds; `crates/vr-remote/server-release.toml`
  (committed: `version`, `[[build]] triple, sha256, size`) for release and `cargo install` builds;
  `dist/release/{vr-server-<triple>, SHA256SUMS}` as the release files. All read by
  `crates/vr-remote/build.rs`.

## Contracts

### Wire (vr-proto)
Launch handshake: the client writes one line `VRC1 <nonce>\n` on the helper's stdin as its first
bytes (`nonce` = 32 lowercase hex, fresh per launch, never on a command line — SEC-R3, SEC-R5).
The helper reads it and writes the start marker once: `\0VRS1 <nonce>\n`. The client drops every
byte before the marker (at most 64 KiB and 15 s, else `StartGarbage` / `Timeout(Starting)`; the
last 4 KiB are kept sanitized for "Details") and sends nothing else until it has seen it.

Frame: `len: u32 LE` (body bytes, 0..=262144) · `stream: u32 LE` · `kind: u8` · body.

| kind | name | dir | body |
|---|---|---|---|
| 1 | Req | c→s | postcard `Request`; opens `stream` (client ids rise, never reused) |
| 2 | Res | s→c | postcard `Result<Response, RpcError>`; closes the stream |
| 3 | Evt | s→c | postcard `Event` on an open stream |
| 4 | Data | both | raw bytes on an open stream (≤ 65536) |
| 5 | End | both | empty; end of Data in that direction |
| 6 | Cancel | c→s | empty; the server answers `Res(Err(Cancelled))` |
| 7 | Credit | c→s | `u32 LE`: more Data bytes the server may send on this stream (PTY output); the initial credit of a PTY stream is 262144 |
| 8 | Ping | c→s | `u64 LE`, stream 0 |
| 9 | Pong | s→c | the same `u64`, stream 0 |

An oversized frame, an unknown kind, a frame for an unknown stream (except late frames of a
stream the receiver cancelled), a `Res`/`Evt` for a stream the client did not open, a decode error, a
field over its bound, or a first request other than `Hello` is a protocol error: the side that sees
it closes the connection. There is no server→client request kind (SEC-R7). At most 64 streams are
open at once (PTY and watch streams count).

Field bounds (R2 writes them as one table in `limits.rs`, enforced right after decode and tested per
field): paths 1..=4096 bytes, no NUL; names ≤ 255 bytes; `String` fields ≤ 256 bytes unless listed
(`RpcError::Io.msg`, `Busy`, `BadRequest`, hello strings ≤ 256; `PathProbe.head` ≤ 256;
`SearchDone.errors` ≤ 32 × 256); `Delete.rels` ≤ 1024; `WatchSet` items ≤ 1024 per request;
`GitRun.args` ≤ 64 × 4096, `stdin` ≤ 1 MiB; `GitProbe.paths` ≤ 256; `Which.names` ≤ 8, each
`[a-z0-9._-]{1,64}`; `PtyOpen.env` ≤ 32; `Search.roots`, `FileList.roots` ≤ 64; batches
(`DirBatch`, `SearchBatch`, `Files`) are split by the sender to fit one frame. No recursive types.

Paths are bytes (`Vec<u8>`). A workspace path is `(root: u32, rel: Vec<u8>)`; `rel` has no leading
`/`, no `.` or `..` components, and may be empty for the root. Containment is decided by the helper
after resolution, never by the client's string (SEC-R11).

    pub const PROTO: u16 = 1;
    enum Request {
      Hello { proto: u16, client: String },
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
    enum Expect { Token(Token), Absent }
    struct Stamp { dev: u64, ino: u64, size: u64, mtime_ns: i128, ctime_ns: i128, mode: u32 }
    struct Token { stamp: Stamp, sha256: [u8; 32] }
    enum Program { Shell, Agent { tool: AgentTool, args: Vec<Vec<u8>> } }   // AgentTool = Claude | Codex (SEC-R18)
    enum Response {
      Welcome { proto: u16, server: String, os: String, arch: String, user: String, uid: u32,
                host: String, home: Vec<u8>, shell: Vec<u8>, install_id: [u8; 16], git: Option<String> },
      Root { root: u32, real: Vec<u8>, dev: u64, ino: u64 }, Ok,     // dev/ino: SEC-R16 root fence
      Dir { truncated: bool },                             // entries arrive before as Evt(DirBatch)
      Stat(FileStat),                                      // { kind, stamp }
      Token(Token),
      ReadDone { token: Token, outside: bool },
      Written { token: Token },
      Deleted(Vec<Result<(), RpcError>>),
      SearchDone { files: u64, matches: u64, elapsed_ms: u64, truncated: bool, errors: Vec<String> },
      FileListDone { truncated: bool },
      GitDone { code: i32, stderr: Vec<u8>, truncated: bool },
      Probes(Vec<Option<PathProbe>>),                      // { is_dir, len, mtime_ns, head: Option<String> }
      Found(Vec<Option<Vec<u8>>>),
      PtyExit { code: Option<i32>, signal: Option<i32> },
    }
    enum Event {
      DirBatch(Vec<DirEntry>),                             // DirEntry { name, kind, ignored }; List and Browse
      Fs(FsWire),                                          // Modified | Created | Removed | Renamed | Rescan | Error
      SearchBatch(Vec<MatchWire>), Files(Vec<(u32, Vec<u8>)>),
      PtyStarted { pid: u32 }, PtyFg { shell: bool, pgid: u32 },
    }
    enum RpcError {
      NotFound, Denied, NotDir, IsDir, Exists, NotRegular, TooLarge { size: u64, max: u64 },
      OutsideRoot { target: Vec<u8> }, BadPath, Conflict { current: Option<Stamp> },
      ChangedWhileReading, Busy(String), Unsupported, Cancelled, Timeout,
      NoGit, GitRefused, NoTool, Proto { server: u16 },
      Io { kind: u8, msg: String },                        // msg ≤ 256, never file content
      BadRequest(String),
    }

Removed by D32: `Hello.resume`, `Resume`, `Welcome.{session, secret, resumed}`, `Event::PtyGap`,
`RpcError::ResumeRefused`, `--resume`, the `run/` socket dir, `detach.rs`.

Stream shapes:
- `List`, `Browse`: `Evt(DirBatch)`* · `Res(Dir { truncated })` (a 20,000-entry listing does not fit
  one 256 KiB frame — proxy fix).
- `Read`: Data* · End · `Res(ReadDone)`. The token is hashed over the bytes sent; the stamp is
  taken before and after, and a difference gives `ChangedWhileReading`. The server caps `max` at
  16 MiB whatever the client asks.
- `Write`: `Req` · Data* · End (client) · `Res(Written | Err(Conflict | TooLarge | …))`. A `size`
  over 16 MiB is refused before any Data is read; more Data than `size` is a protocol error.
- `PtyOpen`: `Evt(PtyStarted)`, then Data both ways and `Evt(PtyFg)` on change, then `Res(PtyExit)`.
  The 17th PTY gets `Busy`.
- `Search`, `FileList`, `Watch`: `Evt`* then `Res` (`Watch` ends only by Cancel or the connection).
- `GitRun`: stdout as Data*, then `Res(GitDone)`.

Seams (server capability → client task that consumes it):
| Server capability | Server task | Client adapter | vr-ide task and screen |
|---|---|---|---|
| Hello / Welcome | R5 | R6 | R28 progress popup; R29 status (`root@host`) |
| Browse | R10 | R17 | R28 remote folder picker (also add-folder in a remote window) |
| OpenRoot, List, Stat, Hash, Read | R10 | R17 | R22 explorer; R23 open |
| Write, Create, Rename, Copy, Delete | R15 | R17 | R23 save + conflict prompt; R22 explorer ops |
| Watch / WatchSet | R12 | R17 | R22 explorer + open-file watch; R27 `.git` watch |
| Search | R12 | R19 | R26 search panel |
| FileList | R12 | R19 | R22 go-to-file |
| GitRun, GitProbe | R13 | R19 | R27 git views |
| Which | R11 | R18 | R25 AI picker ("tool not found on host") |
| PtyOpen / Resize / Signal, Credit | R11 | R18 | R24 terminals; R25 AI |
| Drop timer (EOF / 30 s silence → 60 s → cleanup) | R11 (+ R5 detection) | R18 (link ends with `ConnectionLost`), R21 | R24/R25 "ended: connection lost — Enter to restart"; R29 status |
| Shutdown | R5 / R11 | R6 | R29 close question |
| `Root.dev/ino`, `Welcome.install_id/uid` | R10 / R5 | R21 fence | R29 "not the same server/folder" dialog |
| Errors `Conflict`, `OutsideRoot`, `TooLarge`, `NoGit`, `NoTool`, `Proto` | R15 / R10 / R13 / R11 / R5 | R17 / R19 / R18 / R6 | R23 prompts; R27 notice; R25 notice; R28 reinstall |

### vr-server (helper)
- `vr-server --stdio [--allow-root]`; `vr-server --version`. `main` sets umask 077,
  `PR_SET_DUMPABLE 0`, `RLIMIT_CORE 0`, `PR_SET_CHILD_SUBREAPER`, ignores SIGPIPE, exits when
  `getuid() != geteuid()` or `getgid() != getegid()` (SEC-R28), refuses uid 0 without `--allow-root`,
  reads the `VRC1` line, then calls `vr_server::serve(reader, writer, ServeOptions)`. The library
  entry sets no process-global state, so tests and the testkit can run it in-process.
- `ServeOptions { grace: Duration (60 s), silence: Duration (30 s), fs_prefix: Option<PathBuf> }`.
  `fs_prefix` exists only with the `testkit` feature (never in the musl release build): every absolute
  server path (`OpenRoot`, `Browse`, `home`) is resolved beneath it, so a test can give the "remote"
  folder a path string that also exists as a separate local decoy folder (same-path case, AC-R17,
  SEC-R8). `VR_SERVER_GRACE_MS` may only shorten `grace` (≤ 60000), for the real-process e2e tests.
- Writer: one thread, two queues. Interactive (Res, Evt, Pong, PTY Data) goes before bulk (Read /
  GitRun Data, DirBatch, SearchBatch, Files). Bulk waits at most one 64 KiB frame.
- Path resolution: `resolve(root, rel) -> OwnedFd` with `openat2(RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS)`.
  On ENOSYS (kernel older than 5.6) it walks components with `O_NOFOLLOW` and rejects `..`,
  absolute paths, NUL and empty components; the test suite runs both paths. Reads allow a link that
  leaves the root only with `allow_outside: true` (then `ReadDone.outside = true`; magic links,
  non-regular files and the size cap still apply). Writes and file operations never follow one.
  `Browse` takes an absolute path and returns names and kinds only. (SEC-R11, SEC-R12)
- Read: `O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC` open, `fstat` (regular files only, size ≤ min(`max`,
  16 MiB)), chunked, cancelable. (SEC-R13)
- Write: temp file `.<name>.vr-tmp.<16 hex>` in the target's directory (`openat` with
  `O_CREAT|O_EXCL`, 0600) → receive, check `size` and `sha256` (a torn transfer is thrown away) →
  fsync → take `flock` on the directory fd → if the file already holds exactly `sha256`, answer
  `Written` without a rewrite (this makes a re-sent save harmless, SEC-R15) → re-check `expect`
  (stamp first; hash only when the stamp differs; `Absent` → the name must not exist) → `fchmod` to
  the old mode with setuid/setgid cleared (`new_mode & 0o777` for a new file), `fchown` best effort →
  `renameat` (`Absent`: `renameat2(RENAME_NOREPLACE)`, EEXIST → `Conflict`) → fsync the directory.
  `save_id` answers a duplicate of a request still running on this connection with `Busy`. EBUSY /
  EXDEV on rename → `Io` with the reason, old file untouched, no in-place fallback. On a cut
  connection a Write whose End did not arrive is discarded and its temp file removed at once; a Write
  whose End arrived completes under the lock (SEC-R14).
- File operations: `Create` uses `O_EXCL` / `mkdirat` and makes parents, as the local op does;
  `Rename` uses `RENAME_NOREPLACE`; `Copy` is recursive, copies links as links, never overwrites;
  `Delete` is permanent and recursive (D35), never through a link that leaves the root.
- PTY: `rustix::pty` (`openpt`, `grantpt`, `unlockpt`, `ptsname`) with `std::process::Command` and
  `pre_exec` (`setsid`, `TIOCSCTTY`). `Program::Shell` is the user's login shell from the passwd
  entry (fallback `/bin/sh`), started as a login shell (`/run` types into it, as locally).
  `Program::Agent` runs `claude` or `codex` found on absolute entries of the server's PATH only
  (`NoTool` otherwise), argv only, with arguments checked like local agent spawns (run-4 SEC-8). cwd
  is a root or resolved beneath one. Environment: the helper's own environment,
  `TERM=xterm-256color`, and from the client only names on a fixed allow-list (`COLORTERM`, `LANG`,
  `LC_*`); anything else is dropped by the server too. (SEC-R18, SEC-R19)
- PTY input: per-PTY writer thread with a 1 MiB queue; overflow → that stream ends with `Busy`.
- Process cleanup: every PTY child is a session and group leader and is tracked. On close of a
  PTY or on `Shutdown`: SIGHUP → 5 s → SIGTERM → 3 s → SIGKILL to the group at once, then a sweep of
  adopted descendants (subreaper) with SIGKILL. (SEC-R20)
- Drop (D32, replaces the planner's detach/resume): on stdin EOF, SIGHUP, or `silence` (30 s)
  without a frame, the helper cancels every non-PTY stream (Writes per the rule above), stops reading
  the PTYs (children block on a full PTY instead of running on unseen), waits `grace` (60 s), then runs
  the cleanup ladder on every group and adopted descendant and exits. No socket, no FIFO, nothing
  listens (SEC-R4). Worst case for a half-open link: 30 + 60 + 8 s.
- Search: `vr_search::search_roots` on the resolved roots, `follow_links(false)`, ≤ 10,000 hits,
  ≤ 8 MiB of results, 30 s deadline, regex size limit, mapped to `SearchBatch` (SEC-R23). File list:
  the vr-fs file index walker, ≤ 200,000 paths. Watch: `vr_core::watch::Watcher`, events mapped to
  `(root, rel)`, no directory symlinks followed, at most 4096 watched directories, debounced, `Rescan`
  on overflow (SEC-R29).
- Git: `vr_git::LocalRunner` (the hardened runner used locally today: env_clear, forced config list,
  driver keys blanked, `GIT_ALLOW_PROTOCOL=none`). `args[0]` must be in `vr_git::READ_COMMANDS` and
  every other argument must pass `vr_git::check_args` (the per-subcommand option words vr-git itself
  emits; `-c`, `--config-env`, `--git-dir`, `--work-tree`, `--output*`, `-O*`, `--ext-diff`,
  `--textconv`, `--upload-pack`, `--exec*` always refused; words after `--` are paths that resolve
  beneath a root or the parent-repository ancestor). `cwd` must be a root, beneath one, or an ancestor
  of one (parent repository). `GitProbe` returns metadata, and the text of a file only when it is
  named `HEAD` (≤ 256 bytes). (SEC-R22)
- No log file by default; `VR_SERVER_LOG=1` writes event names, stream ids, sizes and error kinds to
  a 0600 file `<version dir>/log`, capped at 1 MiB with one rotation (SEC-R26).

### vr-remote (client)
    pub struct SshEndpoint { pub ssh: PathBuf, pub target: Vec<OsString>, pub path_env: OsString,
                             pub env_remove: Vec<OsString>, pub cwd: PathBuf }
    // `target` is built by vr-ide from its one validator (`ssh::Target`); vr-remote parses no user text.
    // `cwd` is vr-ide's state dir (inside the fence's allowed set), never a workspace path — this is
    // what lets the login tab and the channels start while the fence is armed (proxy fix).

    pub enum Step { Locating, Downloading { got: u64, total: u64 }, Probing,
                    Uploading { sent: u64, total: u64 }, Starting, Ready }
    pub enum ConnectError { NoHelperBuild, HelperFileMismatch, DownloadOff, DownloadFailed { why },
        DownloadMismatch, NoCurl, Unsupported { os, arch }, NoExec { dir }, BadDir { dir, why },
        NoHasher, NoSpace { dir }, HashMismatch, StartGarbage, Proto { server }, AuthNeeded,
        MasterGone, Cancelled, Timeout(Step), Ssh { code, tail } }

    // builds.rs (R4) + fetch.rs (R33)
    pub struct HelperOptions { pub exe_dir: PathBuf, pub cache_dir: PathBuf, pub download: bool }
    pub fn helper_for(triple: &str, opts: &HelperOptions, progress: &dyn Fn(u64, u64),
                      cancel: &AtomicBool) -> Result<HelperFile, ConnectError>;   // path + compiled sha256 + size

    impl ControlMaster {
        pub fn plan(state_dir: &Path, runtime_dir: Option<&Path>, user_control_path: bool) -> Result<Self, ConnectError>;
        pub fn login_argv(&self, ep: &SshEndpoint) -> Vec<OsString>;   // run by vr-ide in a visible terminal
        pub fn check(&self, ep: &SshEndpoint) -> bool;                 // `ssh -O check`, off the UI thread
        pub fn close(&self, ep: &SshEndpoint);                         // `ssh -O exit` when owned; removes the socket
    }
    pub fn connect(ep: &SshEndpoint, cm: &ControlMaster, opts: ConnectOptions,
                   progress: Sender<Step>, cancel: Arc<AtomicBool>) -> Result<Remote, ConnectError>;

    impl Remote {                      // cheap to clone; each method lives in its own file
        pub fn info(&self) -> &HostInfo;                 // user, uid, host, home, shell, git, install id
        pub fn state(&self) -> LinkState;                // Connected | Stalled | Reconnecting{n} | LoginNeeded | Failed(why) | Closed
        pub fn events(&self) -> Receiver<RemoteEvent>;   // StateChanged, Reconnected, FilesChanged(Vec<PathBuf>), PtysLost(n)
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

- Helper lookup (R4) in order: `<exe dir>/../share/vr-ide/server/<triple>/vr-server`,
  `<exe dir>/server/<triple>/vr-server`, debug builds also `<workspace>/dist/server/…`, then the
  download cache, then (R33) a download. Every candidate is hashed and must equal the compiled sha256
  and size, else `HelperFileMismatch` (or the next candidate for the cache). (SEC-R2 local side)
- Download (R33, D34): only for a triple whose hash comes from the committed release manifest of the
  app's own `CARGO_PKG_VERSION` (dev hashes never download). URL compiled in:
  `https://github.com/mvanvu/vr-ide/releases/download/v<version>/vr-server-<triple>`. Run as the
  local `curl` found on absolute PATH entries, argv only: `--proto =https --proto-redir =https
  --tlsv1.2 --fail --silent --show-error --location --max-redirs 5 --max-filesize <size>
  --max-time 300 --output <cache dir>/…/.vr-server.dl.<16 hex>`, cwd the state dir. Size and sha256
  are checked before the rename to `vr-server` (0500); a mismatch deletes the file and fails with
  `DownloadMismatch`; nothing unverified is ever kept, uploaded or run. Off with
  `remote.helper_download = false` (`DownloadOff`). No other runtime fetch exists; the URL, the hash
  and the size are never taken from the server, a file beside the app or the network.
- ssh commands. vr-ide's own options always come first; nothing is added after the target words.
  - Login (visible terminal): `ssh -o ControlMaster=auto -o ControlPath=<p> -o ControlPersist=no -N <target>`.
    `ControlPersist=no` ties the master to that ssh process, so a crash of vr-ide ends it with the tab's
    PTY (stricter than the threat model's finite persist).
  - Channel: `ssh -o ControlPath=<p> -o ControlMaster=no -o BatchMode=yes -T <target> -- exec sh -c '<SCRIPT>' vr-ide <args…>`.
  - When the user's config sets `ControlPath` (read from `ssh -G`), no `ControlPath` option is
    passed, the login uses `-o ControlMaster=auto -N`, and `close` only ends vr-ide's own ssh (D36 Q10).
  - Never added: `-A`, `-X`, `-Y`, `-L`, `-R`, `-D`, `-W`, `-f`, `ForwardAgent`, `ForwardX11`,
    `StrictHostKeyChecking`, `UserKnownHostsFile`, `PermitLocalCommand`, `ProxyCommand`. A notice is
    shown when `ssh -G` reports `forwardagent yes`. (SEC-R24, SEC-R25)
- Remote scripts: three constants `PROBE`, `UPLOAD`, `LAUNCH`. Each is one line of POSIX sh, ASCII,
  with no `'`, `!`, backslash or newline, so it survives fish and csh login shells, and ends in
  `exec` where it starts the helper. Arguments are positional and must match `[A-Za-z0-9._/:=-]{1,256}`;
  the install dir is passed as `abs:<path>` or `home:<rel>` (no `~`, no `..` component, never under
  `/tmp`, `/var/tmp`, `/dev/shm`, `/run/user`). No host name, server path, secret, nonce or typed text
  is ever an argument (SEC-R3). A unit test enumerates every builder and asserts both rules. Answer
  lines start with the constant tag `vride1:`; other output is ignored.
  - `PROBE <dir> <verid> <sha>` → `vride1: os=… arch=… state=ok|missing|mismatch|badperm hasher=sha256sum|shasum|openssl|none`.
  - `UPLOAD <dir> <verid> <sha> <size> <tmpid>`, binary on stdin: umask 077; base dir and version
    dir made with `mkdir` (never `-p` through a link); each checked with `ls -ldn`-style tests: a
    directory, not a link, owned by the uid, no group/other write; every parent from the install dir up
    to `$HOME` (and `$HOME`) owned by the uid or root and not group/other-writable unless sticky
    (SEC-R1); temp file `.vr-server.tmp.<tmpid>` with `set -C`; size and sha256 checked with the
    first hasher found by `command -v` whose path starts with `/`; `chmod 0500`; `mv -f` into place;
    older `.vr-server.tmp.*` removed; a trap removes the temp file. (SEC-R2)
  - `LAUNCH <dir> <verid> <sha> [root=1]`: the same directory and parent checks and the checksum
    again, then `exec` of the helper in the same shell (verify-then-exec in one invocation, SEC-R2).
  - Exit codes 40 missing, 41 mismatch, 42 bad permissions, 43 unsupported, 44 no hasher,
    45 no space, 126 noexec.
  - The install dir setting `remote.install_dir` (vr-config, R28) is checked against the same rules
    before any spawn; a refused value gives a fixed notice and never falls back to a default under
    `/tmp` (D19).
  - No `sudo`, `su`, `doas`, setuid or `chmod +s` anywhere (grep test, SEC-R28).
- Session: one demux thread and one writer thread. The client treats the server as untrusted:
  frame and field bounds, no local file access by a server-supplied path, no local command, no
  clipboard, settings or URL action from any event (SEC-R7). `Welcome.proto` and `Welcome.server`
  must equal the compiled values exactly: a mismatch fails with `Failed(Proto)` (no reinstall — LAUNCH only runs bytes matching the compiled sha256; R14 review). Server
  text (`host`, error strings, names) is shown only through `ui/safe_text.rs::sanitize` with a cap;
  the title and status use the validated target, never `Welcome.host` (SEC-R10, SEC-R21). Client
  buffers mirror the server caps (SEC-R29). Ping every 5 s; 15 s without any frame → `Stalled`, the
  ssh channel is killed. In any state other than `Connected` every call fails at once with
  `RemoteError::Disconnected`. Client logs: event names, stream ids, sizes, error kinds (SEC-R26).
- Supervisor: `Connected → Stalled → Reconnecting{n}` with backoff 1, 2, 4, 8, 16, 30, 60, 60, 60,
  60 s (10 tries, SEC-R17), at most one reinstall per cycle; it re-runs only the argv of the connect
  the user started in this run. Each try: `cm.check`; master gone → `LoginNeeded` (vr-ide opens the
  login tab once per cycle); else `LAUNCH`. A fresh helper always (D32). `Welcome.install_id` and
  `uid` must equal the first ones and every re-opened root's `(dev, ino)` must equal the first
  `Root` answer, else `Failed(DifferentServer | DifferentFolder)` and nothing more is sent — before any
  held save, watch or PTY start (SEC-R16). After that: re-arm watches, re-check every open file's
  token (`FilesChanged`), re-send a save whose answer was lost (same `save_id`, same bytes, SEC-R15),
  emit `Reconnected`. At the drop itself every PTY link ends with `ConnectionLost` and `PtysLost(n)` is
  emitted.
- testkit (feature `testkit`): `testkit::remote(dir) -> (Remote, ServerHandle)` runs
  `vr_server::serve` on a thread over a pipe pair; `testkit::remote_at(server_dir, path_prefix)` uses
  `fs_prefix` for the same-path case; `ServerHandle::{cut(), heal(), kill()}` simulate a drop.
  `tests/bin/fake-ssh` is a shell shim that runs the remote command locally with `HOME` set to a temp
  dir (and can print a banner first, or demand a password to test BatchMode).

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
- `RemoteFs`: maps an absolute path to `(root, rel)` by the open roots only to pick the root index
  (the helper decides containment); a path under no root → `OutsideRoot`. `children` answers from a
  cache or waits at most 300 ms, then returns `WouldBlock` and sends a synthetic
  `FsEvent::Modified(dir)` when the listing arrives. Open, save, reload and the file operations are
  blocking calls with a deadline (10 s + 1 s per MiB); vr-ide runs them through a job (below).
  Tokens are kept per path inside `RemoteFs`; own saves are recorded so the watcher does not echo
  them. `allow_outside` is set only by the caller after the user's yes for that link path in this
  session (SEC-R12).
- Injection: `App.place: Place` with `enum Place { Local(Arc<LocalFs>), Remote(RemotePlace) }`,
  `App::fs() -> Arc<dyn WorkspaceFs>`, `App::remote() -> Option<&Remote>`. Call sites that switch
  to `app.fs()`: `app.rs` (open_path :753, watcher :563/:662/:765/:821, check_disk :1738/:1757,
  file index :1839), `commands/file.rs` (:76, :465, :466, :639, :675), `commands/explorer.rs`
  (:208, :301, :1036, :1038, :1139, :1291, :1469 and delete), `workspace.rs` (`Root::missing`),
  `git.rs` (watcher :729, discovery :549), `commands/search.rs` (:556), `commands/terminal.rs`
  (`spawn_sized` :1026, the one spawn point of every terminal child), `ai/mod.rs` (tool lookup).
  Line numbers are from 7e0f00a; T2/T5/T8/T9 move them — each task re-finds its sites.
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
        pub fn set_trap(on: bool);                         // guard test binaries: a violation panics
        pub fn check(path: &Path) -> io::Result<()>;       // Err(Unsupported, "remote path used on the local disk")
    }
    // Armed: a relative path, a path with a `..` component, or a path outside every allowed dir is
    // refused (the process cwd is local, so a relative path would land on the local disk). Unarmed:
    // one atomic load.

### vr-term and vr-git seams
    pub trait PtyControl: Send + Sync {
        fn resize(&self, cols: u16, rows: u16, px_w: u16, px_h: u16) -> Result<(), TermError>;
        fn signal(&self, sig: PtySignal) -> bool;                      // Hup | Kill; false once exited
        fn foreground(&self) -> Option<Foreground>;                    // { shell: bool, pgid: u32 }, last known
        fn pid(&self) -> Option<u32>;
        fn wait(&self, timeout: Duration) -> Option<TermStatus>;      // TermStatus gains ConnectionLost
    }
    pub struct PtyLink { pub output: OwnedFd, pub input: OwnedFd, pub control: Arc<dyn PtyControl> }
    pub struct AttachOptions { pub cols: u16, pub rows: u16, pub scrollback: usize }
    impl Terminal { pub fn attach(opts: AttachOptions, extras: SpawnExtras, link: PtyLink, notify: Notify) -> Result<Terminal, TermError>; }

`attach` reuses `read_loop` / `write_loop` on the two pipe fds (they already work on `OwnedFd`).
The waiter thread calls `control.wait`; `kill`, `hang_up`, `resize*`, `shell_in_foreground`,
`foreground_pgid` and `pid` go to `control`. The emulator (OSC 52 disabled, title rules), marker
scan, attention scan and the alt-screen copy of T3 are unchanged, so SEC-R21 holds by reuse.

    pub trait GitExec: Send + Sync {
        fn run(&self, cwd: &Path, args: &[&OsStr], stdin: Option<&[u8]>, lim: &Limits) -> Result<Output>;
        fn probe(&self, paths: &[&Path]) -> Vec<Option<PathProbe>>;
        fn canonicalize(&self, p: &Path) -> Option<PathBuf>;
        fn shutdown(&self);
    }
    // Options.exec: Option<Arc<dyn GitExec>>; None = today's local runner.
    pub struct LocalRunner;                  // today's `Git`, exported for the server
    pub const READ_COMMANDS: &[(&str, &[&str])];   // every subcommand vr-git issues + the option words it uses
    pub fn check_args(args: &[&[u8]]) -> Result<(), GitRefused>;  // used by the helper (R13); a vr-git test runs every vr-git call through it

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
| Git forwarding | typed RPC per operation (threat model wording); forward `Git::run` with a strict allow-list | forward `Git::run`, server checks `READ_COMMANDS` + `check_args` | one choke point exists already; the allow-list of subcommands and option words gives the "no generic argv" property SEC-R22 asks for, without a second copy of every git call |
| Remote terminals | `ssh -tt` per tab; PTY channel in the helper | helper PTY channel | no shell strings, one cleanup owner, same credit rule for all |
| Terminals across a drop | resume socket; end at the drop | end at the drop (D32) | no listening socket (SEC-R4); reattach is phase 2 |
| ControlMaster path | per host (shared by windows); per window | per window (`cm/<pid>-<rand>`, D36 Q6) | clear ownership: closing one window never cuts another; cost is one login per window |
| Version directory name | crate version; version + hash | `<version>-<hash12>` | "same version" then always means "same bytes" (A8), also for dev builds |
| Server hash check | helper checks itself; external tool | `sha256sum` → `shasum -a 256` → `openssl dgst`, absolute paths, else refuse | an unverified binary must not vouch for itself |
| Hash baking | embed binaries; manifest + build.rs | manifest read by `vr-remote/build.rs`: env override → dev `dist/` (inside the git checkout only) → committed release manifest | small editor binary; a build without helpers still compiles and says so on connect |
| Helper for `cargo install` users (D34) | download inside `build.rs`; embed in the binary; download on first connect | download on first connect from the pinned HTTPS release URL with the compiled hash, through the local `curl` (proxy reading P-3) | cargo has no install hook and cannot place files beside the binary; network in `build.rs` breaks offline builds; embedding doubles the binary; `curl` adds no crate and the pinned hash makes the transport untrusted-safe |
| Slow remote calls | block the UI with a deadline; jobs | jobs for open/save/ops; 300 ms budget for listings | project rule: no blocking I/O on the UI thread |
| Missed local path | review only; command guard; guard + fence + source audit | all three (below) | this is the main risk of the phased option |
| Command guard storage | a `place` field on every command spec; one table in `place_table.rs` keyed by command id | one table (proxy change) | no edit to 18 command files that T8 and R22–R27 also edit; a test fails when a registered command or slash name has no row, the same guarantee as a field |
| Go-to-file | refuse in phase 1; server file list | server file list | `FileIndex::from_paths` exists, so the cost is small and the feature is core |
| Delete | trash on server; permanent with a question | permanent with a question (D35) | no trash convention to rely on over ssh |
| Tests | localhost sshd by default; in-process + sshd for QC | in-process server + real helper child + fake ssh; the user-level sshd test runs when `sshd` is installed (D33), else skips with a visible reason | sshd needs the user's apt step first |

## Blocking local paths in a remote window (main risk)
Four layers; the first three are structural.
1. **Document backing.** A remote document is `Backing::External`; every local disk method on it
   returns `DocError::NotLocal`. A forgotten `doc.save()` cannot write.
2. **Process fence.** One window is one process (`event_loop.rs:555`, `desktop.rs:365`). When the
   window turns remote, `vr_core::fence::arm(allowed)` is called with vr-ide's own config, state and
   cache directories. The local I/O entry points of the lower crates call `fence::check(path)` first
   and refuse relative paths, `..` paths and paths outside the allowed set: `Document` load and
   write, `Watcher::watch*`, `vr_fs::ops::*`, `Tree::children`, `FileIndex::build*`, the vr-search
   walk and replace, the local git spawn (`cwd`), `Terminal::spawn_with` (`cwd`). In a local window
   the check is one atomic load. The login terminal and the ssh channels use the state dir as cwd.
   - Arming policy (proxy fix): the fence is process-global and `cargo test` runs a crate's unit tests
     as threads of one process, so arming it in a unit test would break the tests running beside it.
     `App::become_remote` calls `fence::arm` only when `place::FENCE_ENABLED` is true:
     `cfg(not(test))` in vr-ide, so production and vr-ide's integration-test binaries arm it and unit
     tests (`src/*_tests.rs`) never do. Every test that arms the fence lives in its own integration
     binary (`crates/<crate>/tests/fence.rs`, `crates/vr-ide/tests/remote_guard.rs`), one process
     each, serialised by a mutex inside.
3. **Command guard.** `place_table.rs` holds `Where` (`Any | RemoteOk | LocalOnly(&'static str)`)
   for every command id and slash command name. `App::run_command` (`app.rs:1312`) and the slash
   runner (`commands/slash.rs:958`) are the only dispatchers; they refuse `LocalOnly` in a remote
   window with "<feature> is not available in an SSH workspace yet". A test fails when a registered
   command or slash name has no row, or a row names nothing registered.
   - `LocalOnly` in phase 1: `search.replace_project`, `explorer.replace_folder`, `ai.changes`,
     `ai.keep`, `ai.revert`, `workspace.save_as`, `ssh.connect` (plain tab), `/config`, `/keymap`,
     `/keys` (they open local files, D36 Q5), `/recent`, the AI account, usage, history and login
     actions, the monitor.
   - Path completion returns nothing in a remote window; recent files are not recorded; the
     welcome CPU/RAM block is hidden; `workspace.add_folder`, `/ws add`, `/ws open` and the AI
     picker's "+ Add folder…" use the remote picker and `open_root`.
4. **Source audit (ratchet).** A vr-ide test scans non-test sources for `std::fs`, `fs::`,
   `File::`, `OpenOptions`, `read_dir`, `canonicalize`, `metadata(`, `.is_dir()`, `.is_file()`,
   `.exists()`, `Command::new`, `Document::open`, `Tree::new`, `Watcher::new`, `Terminal::spawn`,
   `search_roots`, `Repo::discover`, `vr_fs::ops::`. A hit is allowed only in a file on the
   `LOCAL_STATE` list (cli, main, desktop, config_reload, recovery, session, theme, ai/accounts,
   ai/login, ai/usage, ai/limits, ai/history, ssh/*, monitor, place.rs) or on a line marked
   `// place: local-state`, `// place: fenced` or `// place: guarded`. R34 adds it with per-file
   baseline counts (they may only go down); R35 switches it to strict.
   - Files on `LOCAL_STATE` are exempt from the audit, so each gets one runtime check instead:
     `ai/accounts`, `ai/login`, `ai/usage`, `ai/limits`, `ai/history` are never called in a remote
     window (R25 test with a spy); `session` writes no server path into local fields (R29 test);
     `recovery` names remote entries with the host prefix and writes only inside the recovery dir
     (R23 test with a `../../x` remote path).

Guard tests:
- **Same-path command sweep** (R34 skeleton, completed in R35): `crates/vr-ide/tests/remote_guard.rs`
  (own process) builds a remote window on `testkit::remote_at` whose remote folder path string is a
  local decoy folder with files, while the server's bytes live in another temp dir; the fence is in
  trap mode. Every registered command and slash command runs with representative arguments, plus the
  explorer operations, a save, a terminal start and an AI start. Asserted: no fence violation, the
  decoy's snapshot (paths, sizes, mtimes, hashes) is unchanged, no local spawn other than the allowed
  ssh/curl (spy), every `LocalOnly` command produced its notice, the server directory holds the
  expected changes. Variant: the remote folder path equals the test's `HOME` layout, so remote
  `.config/vr-ide/…` paths overlap the fence's allowed dirs — writes to them still go to the server
  (Backing::External + RemoteFs), and the sweep proves it.
- **Decoy tests** per lower crate (`tests/fence.rs` in vr-core, vr-fs, vr-search, vr-git, vr-term):
  each fenced entry point is called with a path beneath the decoy while the fence is armed; all refuse,
  relative and `..` paths refuse, the decoy is unchanged.
- Limit, stated plainly: a direct `std::fs` call in vr-ide that does not pass a fenced entry
  point is caught by the audit, not at run time. That is why the audit ends strict.

## Test strategy
- Unit, per crate: codec (random and truncated bytes never panic, proptest 100k cases on both
  decoders, no allocation above 2× the frame cap; every field bound; golden bytes for every
  message), path resolution (traversal, links, magic links, races through a hook, openat2 forced
  off), save CAS (conflict, identical bytes, torn transfer, mode kept with setuid dropped, cut before
  and after End), scripts (character rules; run through the fake ssh under `dash`, and `busybox sh`
  when present), argv builders (golden lists, forbidden words), helper download (fake curl: good,
  truncated, tampered, oversized, redirect to http, no curl), supervisor (state table on a manual
  clock).
- In-process integration: the `vr-fs` conformance suite (feature `test-util`) runs against
  `LocalFs` and against `RemoteFs` on the testkit, so both give the same results for the same
  operations. vr-ide tests use `App` + testkit with ratatui `TestBackend` snapshots; they never arm
  the fence (arming policy above).
- Real helper process (R30, `crates/vr-remote/tests/e2e_*.rs`, built helper located through a
  small test helper; the leader runs the musl build once before R30): client ↔ helper over pipes and
  through the fake ssh. Covered: banner and fake marker before the real one, install into a temp HOME
  (fresh, reuse, mismatch, tampered binary, bad permissions on dir and parents, no hasher,
  concurrent), kill of the channel in the middle of a save (old file intact, no temp left), kill after
  the rename before the ack (re-sent save succeeds, inode unchanged), drop → no process of the
  session left after grace + ladder (`VR_SERVER_GRACE_MS` shortened; `/proc` scan as in
  `vr-term/tests/common`), heartbeat loss, no listening socket (`/proc/<pid>/net/*` against
  `/proc/<pid>/fd`), canary strings absent from both logs, reconnect into a second temp HOME (other
  install id) → zero writes.
- sshd (D33): one test in `e2e_sshd.rs` runs a user-level `sshd` on 127.0.0.1 (temp host key,
  `authorized_keys`, high port, stopped after) when `/usr/sbin/sshd` exists, else it reports a visible
  skip: ControlMaster login through a PTY, install, kill of the master, re-login. QC also runs the
  window walk against this sshd (D26).
- QC walk on the real build (window and `--tui`) with the fake ssh and the user-level sshd, reusing
  `qa-artifacts/T3/tui_drive.py`.

## Build strategy for the helper
- `scripts/build-server.sh`: `cargo zigbuild --release -p vr-server` for
  `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` (run through `run-heavy.sh` by the
  team), strip, copy to `dist/server/<triple>/vr-server`, write `dist/server/manifest.toml` with
  sha256 and size. `--check` verifies an existing `dist` against its manifest. `dist/` is ignored
  by git.
- `scripts/build-server.sh --release` (D34): the same build, then `dist/release/vr-server-<triple>`
  and `dist/release/SHA256SUMS`, and it rewrites the committed `crates/vr-remote/server-release.toml`
  (`version = <workspace version>`, triple, sha256, size). It prints the maintainer's next steps
  (commit the manifest, tag `v<version>`, upload the two files and `SHA256SUMS` to that release) and
  runs none of them: publishing is an outward step for the user.
- `crates/vr-remote/build.rs` reads, first match wins: `$VR_SERVER_MANIFEST`; `dist/server/manifest.toml`
  only when building inside the vr-ide git checkout (workspace `Cargo.toml` + `.git` beside it); the
  committed `server-release.toml` when its `version` equals `CARGO_PKG_VERSION` (marked "release" so
  a download is allowed). `rerun-if-changed` on each, `rerun-if-env-changed`. No manifest → an empty
  table and `ConnectError::NoHelperBuild` at connect time. Never any network access in `build.rs`.
- `scripts/install.sh`: runs the build script when zig is present, `cargo install --path crates/vr-ide`,
  then copies the helpers to `<cargo root>/share/vr-ide/server/<triple>/`; without zig it installs the
  app only and says the helper will be downloaded on first connect.
- Order for a release: helper first, then the manifest commit and the tag, then the app. R4 proves
  the musl build early on the skeleton with every dependency linked; the leader repeats it on the full
  helper before R30 (shared build step, run once).

## Toolchain (new crates)
| Tool | Version | Checked via | Date |
|---|---|---|---|
| rustup stable | as project profile | profile | 2026-11-24 |
| musl targets x86_64 + aarch64 | installed | `rustup target list --installed` (E1) | 2026-11-28 |
| zig, cargo-zigbuild | installed (`~/.local/bin/zig`, `~/.cargo/bin/cargo-zigbuild`) — team and maintainer only, never users (D34) | `which` | 2026-11-28 |
| postcard | 1.2.0 (stable; 2.0.0-rc.1 exists and is not used) | research; R1 confirms with `cargo info` | 2026-11-28 |
| sha2 | 0.11.2 (fallback 0.10.9, already in `Cargo.lock`) | `cargo search` | 2026-11-28 |
| rustix | 1.1.6 (workspace), features `pty`, `termios`, `process`, `fs` for the helper (no `net`: no socket, D32) | `Cargo.toml` | 2026-11-28 |
| curl (local, runtime, optional) | system `/usr/bin/curl` | `which` | 2026-11-28 |

R1 checks BASE-8 (published at least 14 days ago) for postcard and sha2 and reports before adding.

## Reuse list (BASE-16)
- `crates/vr-ide/src/ssh/mod.rs`: `Target::parse` (the one validator), `find_in_path`, `child_path`, `probe` (`ssh -G` with deadline), `Nonce`.
- `crates/vr-ide/src/ssh/config.rs` `hosts`; `ssh/recent.rs` (pattern for the 0600 `remote-recent` file).
- `crates/vr-ide/src/commands/ssh.rs`: `session_path`, `withheld_env`, `rows` / `fit_row` (host list rows), the probe thread pattern.
- `crates/vr-ide/src/commands/terminal.rs`: `spawn_sized` (single spawn point), `without_stray_vars`, `quit_allowed_for`.
- T5 `folder_picker.rs`: `FolderPicker::with_reader` and `ui/folder_picker.rs`, unchanged.
- `crates/vr-ide/src/app_workspace.rs`: `run_ws_job` / `drain_ws_job` (job pattern), `open_workspace` (leave question); T9's Replace question for nested folders.
- `crates/vr-ide/src/commands/file.rs`: `prompt_external_change`, `save_doc` outcomes, `discard_and_close`.
- `crates/vr-ide/src/recovery.rs` (0700/0600 recovery copies, `entry_name`, `clean`) and `session.rs` `Keeper`.
- `crates/vr-ide/src/ui/safe_text.rs` `sanitize` for every server string (SEC-R10).
- `vr-core`: `watch::Watcher` + `OwnWrites`, `document` decode/encode. `vr-fs`: `Tree`, `ops`, `FileIndex::from_paths`, `FakeTrash`.
- `vr-search::search_roots`; `vr-git` runner (env_clear, forced config, driver blanking), `Limits`, worker.
- `vr-term`: `read_loop` / `write_loop`, `alt.rs` (T3: last screen after exit), `tests/common` (`group_members`, `wait_group_gone`).
- `qa-artifacts/T3/tui_drive.py`, `T10/vt.py` for QC walks.

## Integration points and how tasks stay disjoint
- **Root `Cargo.toml` / `Cargo.lock`, crate manifests:** only R1 edits them. It adds every crate,
  dependency, dev-dependency and feature the plan names (incl. `testkit` features and the
  `tests/fence.rs` dev-deps). A task that finds one missing reports it; the leader adds it.
- **`vr-proto` messages:** written once by R2 from the contract above and then frozen. A change
  is a leader decision and a new golden file.
- **`vr-server` dispatch:** R1 creates one module file per handler task (`fs_read.rs`,
  `fs_write.rs`, `pty.rs`, `procs.rs`, `search.rs`, `watch.rs`, `git.rs`) as stubs returning
  `Unsupported`; R5 writes `dispatch.rs` calling them. Handler tasks touch only their file.
- **`vr-remote` facade:** R6 defines `Remote`; each adapter adds its `impl Remote` block in its
  own file (`fs.rs`, `pty.rs`, `git.rs`, `search.rs`, `supervisor.rs`, `ssh/*`, `builds.rs`,
  `fetch.rs`). `lib.rs` is stubbed by R1.
- **vr-ide hooks:** R20 adds every registration once: `lib.rs` modules, `App.place` and
  `App.remote_ui`, the guard in `run_command` and the slash runner, `place_table.rs`,
  `remote::tick` in `App::tick`, the `ui/mod.rs` call to `remote_view::render`, and stub files
  `commands/remote.rs`, `remote/{mod,connect,lifecycle}.rs`, `ui/remote_view.rs`,
  `ssh/remote_recent.rs`. Later vr-ide tasks fill their own files. No R task edits a command spec
  table.
- **`app.rs`** is edited in order by R20 → R22 → R23 → R29 (dependencies on the board).
- **Compile units and trees (proxy fix):** a crate's build compiles its whole dependency closure,
  so the rule is not "different crates share the main tree" but: the main tree hosts at most one
  running task per dependency closure; every other task that runs at the same time and whose crate
  depends on (or is depended on by) a crate being edited gets its own worktree. vr-server depends on
  vr-core, vr-fs, vr-search and vr-git (edited by R3, R8, R9); vr-remote on vr-proto, vr-fs, vr-term,
  vr-git; vr-ide on everything. Same-crate parallel tasks (vr-server R10–R13; vr-remote R14, R33,
  R17–R19; vr-ide R22/R24/R26/R27/R28/R34) each get their own worktree with the disjoint file lists
  of the board. Suggested trees are in the board's wave list.
- **Current run:** every vr-ide R task waits until T2, T3, T5, T6, T7, T8 and T9 are committed
  (they edit `app.rs`, the welcome screen, `commands/*`, `keymap.toml`, `workspace.rs`,
  `app_workspace.rs`, `ai/mod.rs`, `ui/ai_view.rs`; T1 is committed). R7 waits for T3's commit and
  for T6 when T6 changes `crates/vr-term/src/terminal.rs`. R32 waits for T4 (`README.md`). vr-proto,
  vr-server, vr-remote, vr-core, vr-fs and vr-git tasks can start now.
- **Snapshots:** each task writes only snapshot files of its own test module.

## Risks & mitigation
| # | Risk | Mitigation in the plan |
|---|---|---|
| 1 | A missed local path writes to the local disk in a remote window | Four layers: `Backing::External`, process fence, command guard table, strict source audit, plus the same-path command sweep (R3, R8, R20, R34, R35). Limit: a raw `std::fs` call in vr-ide is caught by the audit only |
| 2 | Lost or doubled save across a drop | Compare-and-swap with tokens, the identical-bytes rule, whole-transfer check before rename, directory `flock` shared by old and new helper; cut-before-End and cut-after-rename tests in R15/R30 |
| 3 | Tampered or swapped helper on a shared host | 0700 dirs, owner/link/parent checks on every launch, hash from the app, check and `exec` in one shell call (R14); same-uid attacker accepted as in the threat model |
| 4 | Orphan processes or agents spending tokens | PTYs stop being read at the drop, cleanup 60 s later, group ladder, subreaper sweep, close question with counts (R11, R29); `/proc` scan test (R30) |
| 5 | Login-shell output breaks the stream | Nonce on stdin, marker, one-line scripts without quotes, tested under dash and with a banner (R2, R14, R30) |
| 6 | Tampered helper download | HTTPS-only pinned URL, compiled sha256 + size, verified before keep and again before upload, no download for dev hashes (R33) |
| 7 | Static musl build fails on a dependency (`trash`, `notify`, grep crates) | R4 builds the skeleton with all dependencies linked in the first wave; fallback is to drop the `trash` dependency from the helper build with a vr-fs feature |
| 8 | vr-ide wave conflicts with the running T tasks | vr-ide R tasks wait for T2/T3/T5/T6/T7/T8/T9 commits; R20 adds every hook once; the guard table avoids touching command files |
| 9 | UI freezes on a slow link | 300 ms budget, jobs for open/save, fail-fast once stalled |
| 10 | Local regressions from the seams | `LocalFs` is delegation only; `GitExec` and `attach` are additive; the conformance suite runs on `LocalFs` |
| 11 | Remote search differs from local (unsaved buffers are not searched) | Stated in docs; phase 2 |
| 12 | Old helper directories pile up (every dev build has its own id) | Documented; prune is phase 2 (D36 Q12) |
| 13 | Global fence breaks parallel unit tests | Arming policy: only production and dedicated integration binaries arm it |
| 14 | The frozen contract turns out to lack a field | The golden test makes a change visible; a change is a leader decision, not a silent edit |
| 15 | Release manifest and published files drift | `--release` writes both from one build; `--check` and the download's hash check catch a drift on first connect |

---

## Proxy review
R-PR, opus reviewer, mode review (plan), 2026-11-28, on `02_plan-remote-raw.md` with D9–D19,
D32–D36 and `02_threat-model-remote.md` (SEC-R1..SEC-R29). Approval by proxy under D25.

### Changes made
Decisions applied:
- P-1 (D32) Resume socket removed: R16 dropped; `Hello.resume`, `Resume`, `Welcome.{session,secret,resumed}`,
  `PtyGap`, `ResumeRefused`, `--resume`, `run/`, `detach.rs` and rustix `net` removed. The drop timer
  (stop reading PTYs, 60 s grace, cleanup) moves into R11 with the detection in R5. R21 is M (fresh
  helper only). R24/R25 show "ended: connection lost — Enter to restart" and restart (AI with
  continue). AC-R15 rewritten; spec scope, flows 7–8, screens and out-of-scope updated.
- P-2 (D33) sshd test becomes part of R30 and the QC walk when `/usr/sbin/sshd` exists (visible skip
  otherwise).
- P-3 (D34) R4 now also writes release files, `SHA256SUMS` and the committed release manifest; new
  task R33 adds the download-and-verify path. Reading to confirm on return: "cargo install fetches"
  is done on first connect, not inside `cargo install` (cargo has no install hook and cannot place
  files beside the binary; network in `build.rs` breaks offline builds; embedding doubles the
  binary). Security: URL and hash compiled in, HTTPS-only incl. redirects, size cap, verify before
  keep and before every upload, no download for dev hashes, setting to turn it off, no other runtime
  fetch. AC-R21 rewritten.
- P-4 (D35, D36) delete, `--session`, AI login, local config files, one master per window, root,
  16 MiB, host forms, user ControlPath, old helper dirs: planner defaults recorded as decisions.

Contract fixes (would have hit a later task):
- P-5 `List`/`Browse` returned all entries in one `Res`; 20,000 names do not fit a 256 KiB frame →
  `Evt(DirBatch)`* then `Res(Dir { truncated })`.
- P-6 Every string/list field now has a cap (one table in `limits.rs`); batches split to fit a frame
  (SEC-R6).
- P-7 `Root` gains `dev, ino` and the supervisor compares `uid` and each root's `(dev, ino)` on
  reconnect (SEC-R16 asked for both; the raw contract only carried the install id).
- P-8 Nonce moved off the command line to the first stdin line `VRC1 <nonce>` (SEC-R3, SEC-R5);
  scripts answer with a constant tag; upload temp id is a separate non-secret argument; start timeout
  10 s → 15 s (SEC-R5).
- P-9 `Program::Exec` (any program) replaced by `Program::Agent { Claude | Codex }` + `Shell`
  (SEC-R18); `VR_IDE` dropped from the env allow-list (SEC-R19); `NoTool` error added.
- P-10 Write details: setuid/setgid cleared, `new_mode & 0o777`, `Absent` via `RENAME_NOREPLACE`,
  server-side 16 MiB cap before Data, cut-before-End discards and removes the temp, cut-after-End
  completes under the lock (old helper alive during the 60 s grace and the resend share the dir lock).
- P-11 Git: `READ_COMMANDS` becomes a table of subcommands and option words with `check_args`
  enforced by the helper (SEC-R22 "no generic argv").
- P-12 Initial PTY credit 262144; PTY input queue 1 MiB; 64-stream cap counts long-lived streams.
- P-13 Limits aligned to the threat model: 16 PTYs (was 32, SEC-R29), helper silence 30 s (was 45,
  SEC-R20), reconnect ≤ 10 tries with backoff to 60 s (was 20 tries / 10 min, SEC-R17), search caps
  10,000 hits / 8 MiB / 30 s (SEC-R23), parent-dir checks up to `$HOME` on every launch (SEC-R1),
  `/run/user` refused for the install dir.
- P-14 `SshEndpoint.cwd` = state dir, so the login tab and channels start while the fence is armed;
  fence refuses relative and `..` paths (the process cwd is local).

D11 guard fixes:
- P-15 Fence arming policy: the global fence is never armed in unit tests (it would break the tests
  running beside them in the same process); fence tests move to `tests/fence.rs` per crate and the
  sweep to `crates/vr-ide/tests/remote_guard.rs`.
- P-16 Same-path case made testable: `ServeOptions.fs_prefix` (testkit only) gives the remote folder
  a path string that is also a local decoy; the sweep snapshots the decoy (SEC-R8 verify).
- P-17 `LOCAL_STATE` files are audit-exempt, so each gets a runtime check: AI account/history files
  never touched in a remote window (R25), session writes no server path into local fields (R29,
  SEC-R9: the raw plan left tabs/expanded/terminal/AI paths in `session.toml`, which a later local
  start would open on the local disk), recovery entries prefixed and confined (R23, SEC-R27).
- P-18 SEC-R8 asks for a remote path type with no `AsRef<Path>` (compile-time). The plan keeps
  `Path` for remote documents so the UI is reused; the compile-time check is replaced by
  Backing::External + fence (runtime) + strict audit + same-path sweep. Proxy decision under D25:
  accepted as equivalent for phase 1 because wire paths are `(root, rel)` and never `Path`, every
  lower-crate local entry is fenced, and the audit ends strict; noted for the final review.

Board fixes:
- P-19 Command guard as one table (`place_table.rs`) instead of a field on 18 spec tables: R20 no
  longer edits files that T8, R22, R24, R25, R26 touch.
- P-20 R20 split: R20 place core + guard (L) and new R34 audit baseline + sweep skeleton (M, beside
  the vr-ide wave). R30 split: R30 e2e + sshd (2 jobs) and new R35 audit strict + full sweep; the full
  musl build is a shared step the leader runs once before R30 (technical-design 6, 6e2).
- P-21 Dependencies on the running tasks: R20 (hence every vr-ide R task) also waits for T8 and T9
  (keymap, commands, workspace files) and T3; R7 also waits for T6 if it touches vr-term's
  `terminal.rs`; R32 waits for T4 (README).
- P-22 Trees: the "different crates share the main tree" rule was wrong for dependent crates (a
  vr-server build compiles vr-fs/vr-git mid-edit) → one task per dependency closure in the main tree,
  others in worktrees; R3 starts in a worktree beside R1.
- P-23 R30 no longer waits for vr-ide tasks (it tests vr-remote ↔ helper); it runs after R21 beside
  the vr-ide wave. REAL/EASE added to R26/R27 (`ui`). SEC-R ids replace every `SEC-R?`.

### SEC-R → task → test
Blockers (bold) ship in the task that introduces the component.

| SEC-R | Task(s) | Test that proves it |
|---|---|---|
| **R1** install dir ownership/modes | R14 (scripts), R28 (`remote.install_dir` validation) | shim tests: dir as symlink, 0777, other owner (seam), `HOME` 0777, parent group-writable; setting `/tmp/x`, `~/a/../b`, `~/a;b`, `/run/user/1/x` → refused, binary not executed (shim log), constant notice |
| **R2** integrity, atomic install, verify before exec | R14 (remote), R4 (local hash), R33 (download), R30 (evidence) | truncated upload → no `vr-server`; tampered installed binary → re-upload, never exec; no hasher → refused; local helper altered → refused before any ssh; two parallel connects → one binary, no temp; R33 fake-curl tampered/truncated/oversized → nothing kept |
| **R3** remote command is a constant | R14 | builder enumeration test (constant + validated args, char rules); fuzz install dir with metacharacters → refused before spawn; grep for `format!` into remote commands; nonce absent from argv |
| **R4** stdio only | R5, R11 (no socket after D32), R30 | `/proc/<pid>/net/*` vs fd test on the real helper; grep `vr-server` for `bind`/`listen`/`UnixListener`/`TcpListener` |
| **R5** sentinel and pre-sentinel noise | R2 (marker), R5 (server), R6 (client cap/timeout), R30 | fake ssh prints MOTD + fake frames + marker with a wrong nonce → works; 1 MiB noise → error, memory bounded; silent shim → timeout at 15 s |
| **R6** bounded decoder | R2, R5, R6 | proptest 100k on both decoders, no panic, alloc ≤ 2× cap; one table test per field bound; grep codec for `unwrap()`/`expect(` on peer data |
| **R7** server cannot command the client | R2 (enum), R6 | exhaustive-match test of server→client variants; fuzzed event stream with a local-fs spy → zero writes, zero spawns; Welcome version mismatch → one reinstall then Failed |
| **R8** one place per window | R3, R7, R8, R9 (fence layers), R20 (guard table, arming), R34 (baseline + skeleton), R35 (strict + full sweep), R22–R28 (`fs()` call sites) | per-crate `tests/fence.rs` decoys; same-path sweep in `tests/remote_guard.rs` with decoy snapshot and spawn spy; table-completeness test; P-18 replaces the compile-fail test |
| R9 no local use of remote state | R29 (session), R23 (recovery), R35 | session snapshot of a remote window has empty roots/tabs/expanded/terminal/AI and a `[remote]` section; restore of it in a local window touches no root path (spy); recovery of remote `/home/u/p/a.txt` with a local file of that path → local file untouched |
| R10 sanitize server text | R6 (Details tail), R22, R26, R27, R28, R29 | fake server names/errors with ESC, CR, U+202E, U+2028 → snapshots show caret / `<U+XXXX>` forms in explorer, search, git, progress Details, status |
| **R11** resolution beneath the root | R10 | `../x`, `/etc/passwd`, `a/../../x`, `a\0b`, `/proc/self/root/etc`, parent swapped for a symlink between calls (hook) → refused / stays inside; whole suite with openat2 forced off |
| **R12** symlinks out of the root | R10 (read), R15 (write/ops), R12 (search/watch), R17 (flag), R22 (rows), R23 (prompt) | `k -> ~/.ssh/id_x`, `d -> ~`: read prompts once, second read no prompt; write/save/rename/delete through `k` refused, target unchanged; search/watch report nothing under `~` |
| R13 file types, size, bytes | R10, R17, R23 | FIFO, `/dev/zero` link, 3 GiB sparse → refused/capped within 1 s; NUL/CRLF/BOM/invalid UTF-8 round trip byte-identical |
| **R14** atomic CAS save | R15 (server), R17 (client tokens), R23 (prompt) | changed after open → Conflict, file untouched; cut at 50 % → original byte-identical, temp removed; EBUSY seam → refused, nothing written; mode 04755 → 0755 |
| **R15** idempotent replay | R15, R21, R30 | kill after rename before ack → reconnect replay reports success, inode unchanged |
| **R16** host and root fence | R2 (`Root.dev/ino`), R21, R29 (dialog) | reconnect into a second temp HOME (other install id) → zero writes, notice; root dir replaced by a new dir with the same path → refused; uid change → refused |
| R17 bounded reconnect | R21, R28 (no auto-connect, D36 Q3) | always-failing shim → exactly 10 tries with the backoff on a fake clock, then Failed; `--session` after a remote window → no ssh spawn until the user picks the row |
| **R18** spawn by argv, server PATH rules | R11 (server), R25 (client tool choice) | `./claude` in repo with `PATH=.:/bin` → not run; tool `claude; id` → refused (enum); cwd `../..` → refused |
| **R19** no local env/credentials | R18 (client allow-list), R11 (server filter), R25 (no account dirs) | start with `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `BROWSER`, `SSH_AUTH_SOCK`, `X_API_KEY`, `X_TOKEN`, `VR_IDE` set and an account selected → captured frames hold none; fs spy shows no account-dir access |
| **R20** process lifetime | R11, R5 (detection), R29 (quit guard), R30 | kill -9 local ssh with `setsid sleep 1000 &` and an agent fake → none left after grace + 10 s; close-window text "2 remote terminals, 1 agent" |
| R21 remote output stays inside | R24, R25 (emulator reuse), R29 (title) | remote fake prints OSC 52 set/query, OSC 0 `[SSH: bank]`, OSC 9 with ESC → clipboard spy untouched, title/status show the real host |
| **R22** git hardening | R9 (`READ_COMMANDS` + `check_args`), R13 | `--output=/x`, `-c core.sshCommand=x`, `--upload-pack=x` → refused; repo with `core.fsmonitor=./evil` and a hook → marker file absent; forced-config list shared (same code) |
| R23 bounded search | R12, R19 | 200k files + dir link to `/` → capped, nothing outside, cancel stops CPU within 1 s |
| **R24** vr-ide-owned master | R14, R28 (runtime dir), R29 (`-O exit` on close) | argv tests for own / user ControlPath / plain `/ssh`; dir 0755 or symlink → refused; long HOME → runtime dir, path ≤ 100 bytes; close → shim sees `-O exit` |
| **R25** no widened ssh | R14, R21 | argv snapshot of every ssh spawn in connect + reconnect has no forbidden word and has `BatchMode=yes` on hidden calls; shim demanding a password on the channel → notice + login tab, no hang (10 s) |
| **R26** no content in logs | R5 (helper log), R6 (client), R30 | canary file text, query and env in a full flow at trace → neither log holds them; helper log 0600; dumpable 0 seam |
| R27 remote content at rest | R23 (recovery), R20 (no recents), R28 (`remote-recent` 0600) | perms with umask 022; `../../x` remote path name stays in the recovery dir; no remote path in recent files / file index |
| R28 no elevation | R5, R14, R29 | grep test on scripts; euid≠uid seam → exit, no frames; uid 0 → status snapshot shows `root` |
| R29 resource caps | R5, R10, R11, R12, R6/R17/R18 (client mirrors) | 17th PTY → notice; 1e6 watcher events → bounded queue, one Rescan; fake server streaming PTY output while the UI stalls → client memory flat |

### Not fixable in the documents
None that blocks the build. Items for the leader's `decisions.md` (confirm-on-return): P-3 (download on
first connect), P-18 (SEC-R8 compile-time type replaced by fence + audit + sweep), P-13 (threat-model
limits replace planner limits). Before a release can be downloaded, the maintainer has to publish
the release files (outward step, not part of this run).

## Amendment (2026-11-29, FR-14): PTY input credit, PROTO 2
- Wire contract: PROTO is 2. New server→client frame `InputCredit` (kind 10, u32 LE, never on stream 0) grants back PTY input bytes after the helper has written them to the PTY; initial credit `INITIAL_PTY_INPUT_CREDIT` = 256 KiB per PTY stream. The client deducts before queuing and waits (no deadline; ends on tab close, program exit or link drop). A grant on a non-PTY stream or above the initial credit is a protocol violation. Proto-1 peers are refused at hello.
- P-12: the helper's per-PTY input queue no longer relies on a 1 MiB cap to stop a runaway client; a client within its credit never fills it. The 16-frame per-PTY inbox remains (FR-16).
- P-12 (2026-11-29, FR-16): the per-PTY inbox is bounded by bytes (INBOX_BYTES = the 256 KiB input credit), not by frame count; a client within its credit never fills it.
