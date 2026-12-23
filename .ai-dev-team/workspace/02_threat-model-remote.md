# Threat model: remote workspace over SSH, phase 1 (run 7, R tasks)

Task R-TM. Inputs: `00_research.md` (option 2 "phased", chosen in D16), `00_research/risk.md` (A1–G5),
`00_research/technical.md`, decisions D9–D19, the run-4 and run-5 models
(`../workspace_20261127-2224/02_threat-model.md`, `../workspace_20261128-0608/02_threat-model.md`), the FR-25
`/ssh` model (`../workspace_20261127-1402/02_threat-model_SSH.md`, SEC-S1..S18), README "SSH sessions".
Code read only to anchor existing seams: `crates/vr-git/src/cmd.rs` (env_clear + forced config list),
`crates/vr-term/src/terminal.rs` (`Osc52::OnlyCopy`), `crates/vr-ide/src/recovery.rs` (`entry_name`, `clean`),
`crates/vr-ide/src/ui/safe_text.rs` (`sanitize`). No plan exists yet; components are named after the brief.

Setting: a local editor (window or TUI) drives a helper `vr-server` on a Linux host over the stdio of the
user's system `ssh`. No listener on either side, no public flow.

## Attackers
- **RA1 other users on the server** (shared hosts, NFS homes): can race on world/group-writable paths, read
  world-readable files, see `ps` argv of every process.
- **RA2 a compromised or hostile server** (or its root): controls every byte the helper sends. **The server is
  untrusted to the client**: it may read and corrupt the user's remote files (out of scope), but must never
  gain local code execution, local file read/write, a read of the local clipboard, local credentials or a fake
  vr-ide UI. It can replace the clipboard's content (accepted risk, D-FIX5-1).
- **RA3 untrusted workspace content on the server** (cloned repo, agent output): symlinks out of the root
  (`evil -> ~/.ssh`), FIFOs, `/proc` links, huge files, control/BIDI file names, git config/hooks, a `git`
  or `claude` in the repo.
- **RA4 same-uid programs** (local: A6 / T-24; remote: the agent the helper runs, the user's other
  processes): can use the ControlMaster socket, edit `~/.vr-ide-server`, race paths. Treated as an attacker
  class whose damage is bounded, not prevented.
- **RA5 the network**: drops, half-open links, truncated transfers. MITM is excluded by ssh host keys (never
  weakened by vr-ide).
- **RA6 vr-ide's own bugs**: a remote path used on the local disk, a save to the wrong host after reconnect,
  a refusal guard that misses a local path (the top risk of option 2).

## Assets
| ID | Asset |
|----|-------|
| RS-1 | Local code execution and local files: nothing the server sends may run a local program or touch a local path. |
| RS-2 | Integrity of remote user files (save, CAS, reconnect, symlink escape). |
| RS-3 | The user's server account: the helper binary and its directory (a swapped helper = code exec as the user on every connect). |
| RS-4 | Credentials: ssh keys/agent, local claude/codex tokens and account folders (D19: never copied), server-side git credentials. |
| RS-5 | Unsaved text kept in memory/recovery across drops (D12), incl. remote file content stored locally. |
| RS-6 | Truthful place: `[SSH: host]` title, status row, which host a save goes to, one window = one place (D11). |
| RS-7 | Server and local resources: CPU, memory, PTYs, orphan processes, tokens spent by orphan agents. |
| RS-8 | Existing `/ssh` guarantees: SEC-1..5, SEC-S1..S18, SEC-18/38 env discipline, quit guard. |

## Trust boundaries & data flows
| ID | Flow |
|----|------|
| RF1 | Connect: user picks a host → visible terminal tab runs `ssh` (prompts answered there) → vr-ide-owned ControlMaster at `<state>/cm/<hash>` (D17). |
| RF2 | Bootstrap over the master: probe (`uname -sm`, install state) → upload helper from `<install>/share/vr-ide/server/<triple>/vr-server` → verify sha256 against the hash compiled into the app → atomic install in `~/.vr-ide-server/<version>/` (or the configured dir). |
| RF3 | Launch: `ssh <dest> <fixed remote command>` → remote login shell → `vr-server --stdio`; pre-sentinel noise (MOTD, rc echoes) → sentinel → framed channels rpc / pty-N / agent-N / watch. |
| RF4 | Handshake: versions, build hash, arch, uid/euid, install id, roots ↔ client checks. |
| RF5 | File RPC: list/stat/read/write/create/rename/delete relative to a root dirfd; watcher events back. |
| RF6 | Save: buffer + expected version token + save id → helper CAS → ack with new token; reconnect replays held saves. |
| RF7 | PTY/agent: client asks for a terminal or `claude`/`codex` → helper spawns in a new session → bytes both ways → local emulator. |
| RF8 | Search and git: typed request → helper runs walker/matcher or `git` on the server → bounded streamed results → local views. |
| RF9 | Drop/reconnect: heartbeat loss → client "disconnected", buffers kept → backoff reconnect → re-handshake → host fence → revalidate open files → held saves. Server: EOF → 60 s grace → kill process groups → exit. |
| RF10 | Local persistence of remote state: session.toml (remote window), recovery snapshots of remote buffers, recent hosts, logs. |

Boundaries: local app ↔ ssh client (argv only, same uid) ↔ network (ssh) ↔ remote login shell (parses the
remote command string) ↔ helper (same remote uid) ↔ server fs / processes (RA1, RA3, RA4). Data from the
helper crosses into the client as untrusted input.

## Threats
| # | Flow | Threat | Cat. | L | I | Sev. | SEC-R |
|---|------|--------|------|---|---|------|-------|
| RT-1 | RF2 | RA1 replaces or pre-creates `~/.vr-ide-server` / version dir / binary (group/other-writable home, symlink planted) → helper swapped → code exec as the user on every connect. | T/E | M | H | high | R1, R2 |
| RT-2 | RF2 | Truncated or partial upload reused because "the file exists"; hash read from the server instead of the app; verification skipped when `sha256sum` is missing. | T | M | H | high | R2 |
| RT-3 | RF2/RF3 | Remote command string built from config/user/server text (install dir setting, version, host) is parsed by the remote login shell → command injection on the server; long-lived argv leaks to RA1 via `ps`. | E/I | L | H | high | R3 |
| RT-4 | RF3 | Helper listens on TCP/unix socket → RA1 connects and drives file RPC (VS Code's shared-host problem). | E | L | H | high | R4 |
| RT-5 | RF3 | Banner/rc output corrupts the stream or is parsed as frames; huge pre-sentinel output exhausts memory. | D/T | H | M | medium | R5 |
| RT-6 | RF3–RF8 | RA2 sends crafted frames: huge lengths, deep nesting, unknown channel ids, unsolicited responses → client panic/OOM, or a request type that makes the client act locally. | D/E | M | H | high | R6, R7 |
| RT-7 | RF5/RF10 | Server-supplied path or name used on the local disk: same absolute path exists locally (`/home/u/proj`), a local-only command (replace-in-files, trash, file index, `/run`, local terminal, local agent, recovery restore) runs on it → silent local write/exec (D11 broken, RA6). | T/E | M | H | high | R8, R9 |
| RT-8 | RF5/RF8 | Control/BIDI chars in server file names, git output, search hits, error text, hello fields → spoofed UI, escape injection. | S | M | M | medium | R10 |
| RT-9 | RF5 | Path traversal (`..`, absolute, NUL) or symlink in the repo pointing out of the root → read `~/.ssh/id_*`, write `~/.bashrc`; `/proc/self/root` magic links; TOCTOU between check and open by RA3/RA4. | T/I | M | H | high | R11, R12 |
| RT-10 | RF5 | FIFO / device / `/dev/zero` / multi-GB file opened → helper hangs or OOMs; binary/CRLF/BOM corrupted on round trip. | D/T | M | M | medium | R13 |
| RT-11 | RF6 | Torn write on drop mid-save; lost update when the file changed on disk; duplicate save after a lost ack; EBUSY fallback writes in place silently. | T | H | H | high | R14, R15 |
| RT-12 | RF9 | Reconnect lands on a different machine with the same name (DNS/IP change, `StrictHostKeyChecking=no` in the user's config, other install) or a different root → held saves written to the wrong host/file. | T/S | L | H | high | R16 |
| RT-13 | RF9 | Endless reconnect/reinstall loops; auto-reconnect or session restore re-runs a line with `ProxyCommand`/`LocalCommand` without the user. | D/E | M | M | medium | R17 |
| RT-14 | RF7 | Agent/terminal spawned through a shell string, a relative PATH entry (`./claude` in repo), or with local env (`CLAUDE_CONFIG_DIR`, API keys, `SSH_AUTH_SOCK` path) sent over the wire; local claude/codex tokens copied. | E/I | M | H | high | R18, R19 |
| RT-15 | RF7/RF9 | Orphan shells and agents keep running and spending tokens after drop/close; descendants escape the process group with `setsid`; zombie helper when EOF never arrives. | D | H | M | medium | R20 |
| RT-16 | RF7 | Remote PTY output abuses the client: OSC 52 clipboard read (refused) or an oversized write (bounded), OSC 9/777 notifications, title spoofing `[SSH: other]`, drawing vr-ide's last row. Accepted risk (D-FIX5-1): a server can replace the clipboard's content with OSC 52. | S/I | M | M | medium | R21 |
| RT-17 | RF8 | Generic "run git with argv" RPC → `-c core.sshCommand=`, `--upload-pack`, hooks, `core.fsmonitor` from a hostile repo → code exec on the server as the user; search walks out of root through dir symlinks; unbounded results/CPU. | E/D | M | H | high | R22, R23 |
| RT-18 | RF1 | ControlMaster socket in a world-readable/`/tmp` dir, path > sun_path, socket left alive after crash, vr-ide's `-o ControlPath` silently overriding the user's own, forwarding options added (`-A`, `-L/-R/-D`), hidden auth prompts on background channels, host-key checks weakened. | E/I | M | H | high | R24, R25 |
| RT-19 | all | Logs/notices/crash dumps on either side hold file content, search queries, env, ssh argv, pre-sentinel rc output with secrets. | I | M | M | medium | R26 |
| RT-20 | RF10 | Remote buffers in local recovery collide with a local file of the same path and are restored to the local disk; session.toml of a remote window reopened as local paths. | T/I | M | H | high | R9, R27 |
| RT-21 | RF4 | Helper runs with elevated rights (setuid, sudo, euid≠uid) or as root unnoticed. | E | L | H | medium | R28 |
| RT-22 | RF5–RF8 | Resource exhaustion on the server or client: 1e6-entry dirs, watcher floods, unbounded concurrent RPCs/PTYs, PTY output with no backpressure. | D | M | M | medium | R29 |

## Automated abuse (scrapers, bots, AI crawlers/agents)
| Flow | Applies? | Note |
|------|----------|------|
| All | No public flow | No listener on the client or the helper (SEC-R4). The AI agents on the server are programs the user starts; they are RA3/RA4 writers of workspace files, not API clients. |

## Security requirements for implementation

Tests use a fake `ssh` shim on an absolute `PATH` (as the `/ssh` tests do) that runs the helper locally in a
temp `HOME`, an in-process transport pair for protocol tests, and one localhost-sshd integration test where
the environment has `sshd` (G4; skipped with a visible reason otherwise). "Blocker" = the task that
introduces the component must ship the requirement and its test in the same merge; no remote code path lands
without it. Non-blockers must be covered before phase-1 sign-off.

### Install / bootstrap
- **SEC-R1 (install dir ownership and modes) — blocker.** The install root (`~/.vr-ide-server` or the setting)
  and `<version>/` are created with `umask 077`, `mkdir` (never `mkdir -p` through an existing symlink),
  checked with `lstat`: a directory, not a symlink, owner = uid, mode without group/other write; every parent
  from the install root up to `$HOME` (and `$HOME` itself) is owned by uid or root and not group/other
  writable unless sticky. Any failure → refuse with a fixed notice naming the check, no upload, no exec. The
  binary is mode 0700. The install dir setting accepts only an absolute or `~/` path of
  `[A-Za-z0-9._/-]`, no `..` component, and is refused under `/tmp`, `/var/tmp`, `/dev/shm`, `/run/user`, and
  never falls back to them (D19). Checks run on every launch, not only at install.
  Verify: shim tests with the install dir pre-created as a symlink, as mode 0777, owned by another uid (root-
  run test or a seam), `HOME` 0777, setting `/tmp/x`, `~/a/../b`, `~/a;b` → each refused, binary not executed
  (shim log), notice constant.
- **SEC-R2 (integrity: hash from the app, atomic install, verify before every exec) — blocker.** Upload goes to
  `<version>/.vr-server.tmp.<16 random hex>` created with noclobber (`set -C` or `O_EXCL`); the server-side
  sha256 (first found of `sha256sum`, `shasum -a 256`, `openssl dgst -sha256`, absolute paths only) must equal
  the hash compiled into the app for that triple; then `chmod 0700` and `mv -f` onto `vr-server` (rename).
  "Reuse when present" (D10) means the same verification passed in the same remote shell invocation that then
  `exec`s the binary, never "file exists". No hash tool → refuse with a notice (fail closed). The hash is never
  read from the server or from a file beside the app; the local helper file is hashed before upload and a
  mismatch with the compiled hash refuses (packaging error). Leftover `.tmp.*` files older than the current
  attempt are removed. Two concurrent installers converge (each verifies; rename is atomic).
  Verify: shim test with a truncated upload → refused and no `vr-server`; tampered installed binary → re-upload,
  never exec of the tampered one; PATH without any hash tool → refused; local helper file altered → refused
  before any upload (R14 review: the probe runs first and sends nothing of the file); two parallel connects in the same temp `HOME` → one valid binary, no temp left.
- **SEC-R3 (remote command is a constant) — blocker.** Every remote command vr-ide sends (probe, upload, launch,
  prune) is a compile-time constant script; the only variable parts are the version, triple and install dir,
  each validated against `[A-Za-z0-9._/~-]` and passed as positional arguments of `sh -c '<const>' vr-ide
  <arg>…` (single-quoted, so fish/csh/bash login shells pass them unchanged), or on stdin. No host name,
  path from the server, setting text outside that charset, secret, nonce or user-typed text is ever part of
  the remote command line. Local `ssh` is spawned with an argv (no local `sh -c`), found on absolute `PATH`
  entries only, child `PATH` without empty/relative entries (SEC-4 kept). The script uses `exec` so no extra
  shell stays between sshd and the helper.
  Verify: unit test enumerates every remote command builder and asserts the string equals the constant plus
  validated args; fuzz the install dir setting with shell metacharacters → refused before spawn; grep the
  remote module for `format!` into the remote command → only the documented builder.
- **SEC-R28 (no elevation) — non-blocker.** No `sudo`, `su`, `doas`, setuid bit or `chmod +s` anywhere in
  bootstrap (grep test). The helper exits at start when `getuid() != geteuid()` or `getgid() != getegid()`. When
  the remote uid is 0 the vr-ide-drawn status row shows `root` next to the place.
  Verify: grep test on the bootstrap scripts; helper unit test with a seam returning euid≠uid → exit code and
  no frames; hello with uid 0 → status row snapshot contains `root`.

### Framing / handshake
- **SEC-R4 (stdio only) — blocker.** The helper opens no listening socket of any kind (TCP, UDP, unix, abstract)
  and creates no FIFO; its only channel is stdin/stdout of the ssh session. The client passes no `-L`, `-R`,
  `-D`, `-W` for the helper.
  Verify: integration test lists `/proc/<helper pid>/net/{tcp,tcp6,udp,unix}` inodes against
  `/proc/<pid>/fd` → none owned by the helper; grep `vr-server` for `bind`/`listen`/`UnixListener`/`TcpListener`.
- **SEC-R5 (sentinel and pre-sentinel noise) — blocker.** The client sends a fresh 128-bit random nonce on stdin
  after launch; the helper writes a fixed magic + that nonce, and only bytes after it are frames. Bytes before
  the sentinel are capped at 64 KiB (more → protocol error "remote shell printed too much", connection closed),
  never parsed, kept only as a sanitized (SEC-R10) 4 KiB tail for an explicit "details" view. No sentinel
  within 15 s → error, process group of the local ssh killed.
  Verify: shim prints MOTD + fake frames + fake magic with a wrong nonce before the helper → connection works
  and the fake frames are ignored; 1 MiB of noise → error, memory bounded; silent shim → timeout at 15 s.
- **SEC-R6 (bounded decoder, both sides) — blocker.** Frames are `u32 length + channel id + payload`; length cap
  16 MiB (file data is chunked), string fields ≤ 64 KiB, path fields ≤ 4 KiB and no NUL, list fields bounded,
  no recursive types deeper than 8; unknown frame type, unknown channel id, response to an unknown request id,
  or a decode error → protocol error and disconnect (never `panic!`, `unwrap` or unbounded allocation from a
  peer-supplied length). At most 64 outstanding requests per side.
  Verify: `cargo fuzz` (or proptest with 100k cases when fuzz is unavailable) on both decoders with no panic,
  no allocation above 2× the cap; table tests for each bound; grep the codec for `unwrap()`/`expect(` on peer
  data.
- **SEC-R7 (server cannot command the client) — blocker.** The protocol has no server→client request type: the
  server only answers client requests and pushes events on channels the client opened (pty-N, agent-N, watch).
  No event or response makes the client run a local program, open a local path, open a URL, write the
  clipboard (one exception: an OSC 52 write in terminal output, SEC-R21, D-FIX5-1), change settings, or
  install/upgrade anything. Hello fields (versions, arch, install id) must match
  exact expected values (exact version and protocol number, D10/A8): mismatch → reinstall once, then Failed.
  Verify: protocol enum review test (exhaustive match listing allowed server→client variants); fuzzed event
  streams against the client with a local-fs spy → zero local fs writes and zero spawns.

### File RPC + path resolution (and the D11 guard)
- **SEC-R8 (one place per window, typed remote paths) — blocker.** Remote paths are a distinct type (e.g.
  `RemotePath { place, rel }`) that does not convert to `Path`/`PathBuf`; every command passes one place-check
  helper; local-only paths (replace-in-files, file index, trash, monitor, `/run`, local terminal, local agent,
  local AI change capture, account switching with local account dirs, open-in-file-manager, drag-out) refuse in
  a remote window with one fixed notice. Nothing in a remote window calls `std::fs`/`std::process` with a path
  received from the server.
  Verify: one table test runs every registered command and palette entry in a remote window whose remote root
  path also exists locally (temp dir), with a local-fs snapshot (paths, mtimes, hashes) before/after → no local
  change, no local spawn (spy), each refused command shows the notice; compile-fail test that `RemotePath`
  has no `AsRef<Path>`.
- **SEC-R10 (sanitize server text) — non-blocker.** Every string from the helper that reaches the screen (file
  and dir names, tab titles, git output, search hits, error messages, hello fields, pre-sentinel tail) goes
  through `ui/safe_text.rs::sanitize` (or `vr-git` `sanitize_line`) and a length cap before display; tab titles
  and the title bar never contain server text other than sanitized file names.
  Verify: helper fake returning names with ESC, CR, U+202E, U+2028 → snapshots show caret / `<U+XXXX>` forms.
- **SEC-R11 (resolution beneath the root, server-enforced) — blocker.** The roots are fixed when the window
  connects or when the user adds a folder of that server; the helper holds an `O_PATH|O_DIRECTORY` fd per root
  and resolves every request with `openat2(RESOLVE_BENEATH | RESOLVE_NO_MAGICLINKS)`, or on kernels without it
  a component-wise `openat(O_NOFOLLOW)` walk that rejects `..`, absolute paths, NUL and empty components.
  Containment is decided by the helper after resolution, never by the client's string. The client sends root
  index + relative path, not absolute paths.
  Verify: helper tests for `../x`, `/etc/passwd`, `a/../../x`, `a\0b`, `proc` link `/proc/self/root/etc`,
  and a parent dir swapped for a symlink between two calls (RA4 race via a test hook) → all refused or stay
  inside; the same suite runs with the openat2 path forced off.
- **SEC-R12 (symlinks out of the root, D19) — blocker.** Write, create, rename, delete and save whose resolved
  target leaves the root are refused by the helper (not only the client) with an error kind the client shows
  as a notice. A read whose target leaves the root returns `OutsideRoot` unless the request carries
  `allow_outside`, which the client sets only after the user said yes for that link in this session (asked
  once per link path). Explorer shows such links as links and does not expand them; the watcher and search do
  not follow directory symlinks. Hard links cannot be detected and are an accepted risk.
  Verify: repo with `k -> ~/.ssh/id_x` and `d -> ~` → read prompts once, second read no prompt, write/save/
  rename/delete through `k` refused with the original target unchanged; search and watcher never report paths
  under `~`.
- **SEC-R13 (file types, size, bytes) — non-blocker.** Opens use `O_NOFOLLOW|O_NONBLOCK|O_CLOEXEC` then `fstat`:
  only regular files are read (FIFO, socket, char/block device refused); size above the local open cap gives
  the same choice as local files; reads are chunked with cancel; content is passed as bytes and saved
  byte-exact (no encoding, BOM or line-ending change by the transport).
  Verify: FIFO, `/dev/zero` symlinked inside the root, 3 GiB sparse file → refused or capped within 1 s;
  round trip of a file with NUL, CRLF, BOM, invalid UTF-8 → byte-identical.

### Save CAS + reconnect
- **SEC-R14 (atomic CAS save) — blocker.** Each open returns a server version token (dev, ino, size,
  mtime ns, sha256 of the bytes read). A save carries the expected token, a random 128-bit save id, the full
  content and its sha256; the helper acts only on a complete frame whose hash matches; it opens the parent
  dirfd (SEC-R11), takes `flock` on the target, re-checks the token, writes `.<name>.vr-tmp.<rand>` with
  `O_CREAT|O_EXCL` 0600 via the dirfd, `fsync`, `fchmod` to the original mode (setuid/setgid bits dropped),
  `renameat`, `fsync` dir. Token mismatch → `Conflict` (overwrite / reload / diff in the client; never silent).
  Rename failing with EBUSY/EXDEV (bind mounts) → no in-place write unless the user confirms in a dialog that
  names the risk. Server values are compared only with server values (no local clock).
  Verify: helper tests: file changed after open → Conflict and file untouched; transport cut at 50% of the save
  frame → original file byte-identical, no temp left after the next start; EBUSY seam → dialog, nothing written
  without confirm; mode 04755 file saved → 0755.
- **SEC-R15 (idempotent replay) — blocker.** A save replayed after a lost ack succeeds without rewriting when the
  file's current sha256 equals the save's content hash (new helper processes have no memory of old save ids);
  otherwise the normal CAS applies. The client holds saves while not Connected and sends them only after
  SEC-R16 and revalidation of each open file's token.
  Verify: integration test kills ssh after the helper renamed but before the ack → after reconnect the replay
  reports success, file written once (inode unchanged by the replay).
- **SEC-R16 (host and root fence on reconnect) — blocker.** The first handshake records the install id (random
  128-bit, created 0600 in the install root at first install), uid, and each root's (dev, ino); reconnect
  compares them before any held save, watcher refresh or PTY restart. Any mismatch → state Failed with a notice
  "this is not the same server/folder", held saves kept in memory and recovery, nothing sent.
  Verify: shim reconnect into a second temp `HOME` (different install id) → zero writes there, notice shown;
  root dir replaced by a new dir with the same path → refused.
- **SEC-R17 (bounded, user-anchored reconnect) — non-blocker.** Auto-reconnect only re-runs the exact argv of a
  connect the user started in this app run; backoff 1, 2, 4 … 60 s, at most 10 attempts, then Failed with a
  Retry action; at most one reinstall per reconnect cycle. A remote window restored from session.toml connects
  only after a keypress when its line matches the SEC-5 local-command pattern (`command`,
  `pkcs11provider`, `securitykeyprovider`, `-I`, `-F` other than `none`); otherwise it may auto-connect.
  Verify: shim that always fails → exactly 10 attempts with the backoff (fake clock), then Failed; restored
  window with `-o ProxyCommand=x` → no ssh spawn until Enter.

### PTY / agent processes
- **SEC-R18 (spawn by argv, server PATH rules) — blocker.** The helper spawns terminals as the user's login shell
  from `getpwuid` (fallback `/bin/sh`) and agents only from the fixed allowlist `claude` | `codex`, resolved on
  absolute entries of the server `PATH` only, with argv (no `sh -c`); agent arguments pass the same validation
  as local agent spawns (run-4 SEC-8); cwd is a root or a directory resolved beneath it (SEC-R11).
  Verify: helper tests: repo containing `./claude` and server `PATH=.:/bin` → `./claude` not run; tool
  `claude; id` → refused; cwd `../..` → refused.
- **SEC-R19 (no local env or credentials cross the wire) — blocker.** The client sends only an allowlist of
  environment values to the helper (`TERM`, `COLORTERM`, terminal size; `LANG`/`LC_*` only if the plan wants
  them); never `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `BROWSER`, `SSH_AUTH_SOCK`, `*_API_KEY`, `*_TOKEN` or any local
  path. No local file under `~/.claude`, `~/.codex`, `<state>/accounts`, `<state>/ai-login` is ever read for a
  remote window (D19). Agent sign-in happens on the server in the agent's own terminal.
  Verify: start vr-ide with those variables set and an account selected → captured hello/spawn frames contain
  none of the names or values; local-fs read spy shows no access to account folders during a remote agent
  start.
- **SEC-R20 (process lifetime) — blocker.** Each PTY child runs in its own session (`setsid`), the helper sets
  `PR_SET_CHILD_SUBREAPER` and tracks all descendants; on explicit window/tab close the group is killed at once;
  on stdin EOF or 30 s without a heartbeat the helper waits the 60 s grace (D19), then SIGHUP, SIGTERM, 5 s,
  SIGKILL to every tracked group and reparented descendant, then exits. The quit guard and window close ask
  first when remote terminals or agents are live, naming their count and agents.
  Verify: integration test: `kill -9` the local ssh with a shell running `setsid sleep 1000 &` and an agent fake
  → after 60 s + 10 s (fake clock seam where possible) no process of that session remains; close-window test →
  quit-guard text lists "2 remote terminals, 1 agent".
- **SEC-R21 (remote output stays inside the session) — non-blocker.** Remote PTY and agent tabs keep the
  existing emulator rules: OSC 52 writes allowed, at most 1 MiB a text; OSC 52 reads refused everywhere, with no
  reply to the program (D-FIX5-1; accepted risk: a server can replace the clipboard's content); notifications
  through SEC-14, titles sanitized and
  capped and never used for the `[SSH: host]` title or the status row, which vr-ide draws from the validated
  destination (SEC-2/SEC-S12) and the hello's place; the last row stays vr-ide's.
  Verify: remote fake prints OSC 52 set/query, OSC 0 `[SSH: bank]`, OSC 9 with ESC → clipboard spy holds the text
  that was set, the query gets no reply, a text over 1 MiB leaves the spy unchanged, title/status snapshot shows
  the real host.

### Search / git through the helper
- **SEC-R22 (typed git operations with the existing hardening) — blocker.** The helper exposes typed read-only
  git operations (the subcommands phase 1 needs: e.g. status, diff, blame, rev-parse, log, show, ls-files),
  not a generic argv; client-chosen values are revisions/paths validated (no leading `-`, paths beneath a root,
  `--` before paths). It runs `git` from absolute server `PATH` entries with the same env_clear + forced config
  list as `crates/vr-git/src/cmd.rs` (`core.fsmonitor=false`, `core.hooksPath=/dev/null`, `core.pager=cat`,
  `GIT_OPTIONAL_LOCKS=0`, `GIT_ALLOW_PROTOCOL=none`, …) by sharing that code, plus its `Limits`. No git
  present → one notice (D19).
  Verify: helper tests: request with rev `--output=/x`, `-c core.sshCommand=x`, `--upload-pack=x` → refused;
  repo with `core.fsmonitor=./evil` and a hook → evil not run (marker file absent); unit test that the forced
  list in the helper equals the vr-git list.
- **SEC-R23 (bounded search) — non-blocker.** Search runs in-process in the helper (`ignore` walker,
  `follow_links(false)`, beneath the roots, `.gitignore` respected, `.git` skipped), with a regex size limit,
  ≤ 10 000 hits, ≤ 8 MiB of result bytes, 30 s deadline, cancel on new query or tab close; the query is never
  placed on a command line.
  Verify: tree with 200k files and a dir symlink to `/` → result capped, no path outside the root, cancel stops
  CPU within 1 s.

### ControlMaster
- **SEC-R24 (vr-ide-owned master, D17) — blocker.** Only remote windows add
  `-o ControlMaster=auto -o ControlPath=<dir>/<12 hex of sha256(dest, user, port)> -o ControlPersist=<finite,
  e.g. 10m>`; `<dir>` is `<state>/cm` (or `$XDG_RUNTIME_DIR/vr-ide-cm` when the full socket path would exceed
  100 bytes; never `/tmp`), created 0700 with the SEC-R1 checks (lstat, owner, no symlink). If `ssh -G <words>`
  shows a `controlpath` other than `none`, or the user's words contain any SEC-3 connection-sharing word, vr-ide
  adds none of these and uses the user's setup. Window close runs `ssh -O exit` on vr-ide's socket. Plain `/ssh`
  tabs keep `-o ControlMaster=no` (SEC-3/SEC-S5 unchanged).
  Verify: argv tests for the three cases; dir pre-created 0755 or as a symlink → refused; long `HOME` → runtime
  dir used, socket path ≤ 100 bytes; window close → shim sees `-O exit`.
- **SEC-R25 (no widened ssh) — blocker.** vr-ide never adds `-A`, `-X`, `-Y`, `-L`, `-R`, `-D`, `-W`, `-f`, `-N`
  (except as the master's own mechanics), `ForwardAgent`, `ForwardX11`, `StrictHostKeyChecking`,
  `UserKnownHostsFile`, `PermitLocalCommand` (outside the SEC-S3 marker) or `ProxyCommand`. Every non-visible
  ssh call (probe, upload, launch, reconnect) adds `-o BatchMode=yes`, so an auth prompt fails fast and opens the
  visible terminal with a notice instead of hanging or leaking prompt text. When `ssh -G` reports
  `forwardagent yes` for the host, one notice says so (not changed).
  Verify: argv snapshot of every ssh spawn in a full connect/reconnect flow contains none of the forbidden words;
  shim demanding a password on the launch channel → notice + terminal tab, no hang (timeout 10 s).

### Logging and local persistence
- **SEC-R26 (no content in logs) — blocker.** Client and helper logs carry event names, channel ids, sizes,
  durations and error kinds only: never file bytes, search queries, env values, PTY bytes, ssh argv beyond the
  destination word, pre-sentinel text or server paths beyond the root index. The helper logs errors only to
  `<install root>/<version>/log` (0600, capped 1 MiB, one rotation), and sets `PR_SET_DUMPABLE 0` and
  `RLIMIT_CORE 0`. Notices never echo typed text (existing rule).
  Verify: run the integration flow at `RUST_LOG=trace` with a file containing a canary string, a query and env
  canaries → grep both logs: no canary; helper log mode 0600; `/proc/<pid>/status` shows dumpable 0 seam.
- **SEC-R9 (no local use of remote state) — blocker.** session.toml records a remote window with its place
  (destination, install id, roots as remote paths) and restoring it never opens those paths locally. Recovery
  entries of remote buffers carry the place and are restored only into a remote window of the same install
  id, never to the local path with the same name.
  Verify: recovery entry for remote `/home/u/p/a.txt` with a local `/home/u/p/a.txt` existing → local file
  untouched after a restore in a local window; session restore test of a remote window → no local fs access to
  its roots (spy).
- **SEC-R27 (remote content at rest locally) — non-blocker.** Recovery snapshots of remote buffers use the
  existing 0600 file / 0700 dir pattern, names from `recovery.rs::clean` prefixed by a hash of the install id
  (no path joining), and are deleted after a successful save or explicit discard. No remote content goes to
  the recent-files list or the local file index.
  Verify: perms test with umask 022; name test with `../../x` remote path → stays inside the recovery dir.
- **SEC-R29 (resource caps) — non-blocker.** Per session: ≤ 16 PTYs + agents, ≤ 64 outstanding RPCs (SEC-R6),
  directory listing pages ≤ 10 000 entries, watcher events debounced with an overflow → "rescan" event instead
  of a flood, PTY output channel with backpressure (bounded buffer, reader paused, PTY frames prioritized over
  file chunks); client-side caps mirror them so a hostile server cannot grow client memory without bound.
  Verify: 17th PTY refused with a notice; 1e6 synthetic watcher events → bounded queue, one rescan; fake server
  streaming PTY output at link speed while the UI stalls → client memory flat.

## Coverage by component
| Component | SEC-R (blockers in bold) |
|-----------|--------------------------|
| install/bootstrap | **R1**, **R2**, **R3**, R28 |
| framing/handshake | **R4**, **R5**, **R6**, **R7** |
| file RPC + path resolution | **R8**, **R11**, **R12**, R10, R13 |
| save CAS + reconnect | **R14**, **R15**, **R16**, R17 |
| PTY/agent processes | **R18**, **R19**, **R20**, R21 |
| search/git through the helper | **R22**, R23 |
| ControlMaster | **R24**, **R25** |
| logging / local persistence | **R26**, **R9**, R27, R29 |

## Accepted risks
- Same-uid programs on the server (incl. the agent the helper runs) can replace the helper between
  verification and exec, read every remote file, and drive the helper's process tree; same uid already owns
  the account (RA4). Server root sees everything.
- Same-uid local programs can open channels through vr-ide's ControlMaster socket while it lives (A6); the
  0700 dir only keeps other users out. `ControlPersist` bounds a socket left by a crash.
- A hostile server can show false file contents, git state and search hits, and corrupt the user's remote files;
  the model only guarantees it gains nothing on the local machine.
- Hard links inside the root to files outside are not detectable; `flock` is advisory, so a non-cooperating
  writer between the token check and rename can still be overwritten (window ≈ the rename).
- Atomic rename changes the inode and breaks hard links of the saved file (same as local saves).
- The server-side `git`, login shell and `claude`/`codex` binaries are trusted for the server account (they are
  the user's own programs on that host).
- The user's ssh config (`ProxyCommand`, `Match exec`) runs on connect and on auto-reconnect exactly as in a
  terminal; SEC-R17 only keeps replay from session files visible.
- `ps` on the server shows the helper command line (constant, no secrets per SEC-R3) to other users.

## Gaps for the leader / planner
- The client must decide the PTY-on-drop UI: D19 keeps processes 60 s, but a reconnect starts a new helper, so
  terminals cannot be reattached in phase 1 (no daemon). The quit guard and the "disconnected" notice should
  say terminals end after a drop; otherwise users expect a reattach.
- Server hash tool fallback (SEC-R2) fails closed on hosts without `sha256sum`/`shasum`/`openssl`; if that is
  too strict, the planner can add a verified tiny pre-stage, but must not skip verification.
- AI change capture (run-4 SEC-9..13) for remote agents is refused in phase 1 (SEC-R8) unless a task moves it
  into the helper.

## SEC-S1..S9 close-out (S14, SSH workspace as places; plan `02_plan-ssh-ws.md` §5)
Status after gate 1b on 9610bb7 (QC_PASS: `cargo test -p vr-ide --test remote_guard -- --test-threads=1` 25/0; workspace without remote_guard_ 4516/0; clippy and fmt clean; `05_qc_report.md` GATE1b). Test paths are repo-relative; all in the `crates/` tree. The process fence (S12, S13a, D214) is retired and its checks are replaced by the typed place model below, so the old "fence" wording of this model no longer applies.

| ID | Status | Mitigation as built | Evidence (test) |
|---|---|---|---|
| SEC-S1 place confusion (blocker) | mitigated | `At { place, path }` has no `AsRef<Path>`/`Deref`; `LocalPath` only from `At::local()`; `PlaceFs` refuses a foreign `At` with no I/O; `Document` server buffers are `Backing::External` and every local disk method returns `NotLocal` (crates/vr-core/src/place.rs, document.rs, crates/vr-fs/src/place.rs) | `vr-fs/tests/place.rs::placefs_refuses_foreign_at`; vr-core `place.rs` compile_fail doctests (E0308, E0599, E0277, E0603); `vr-core/src/document.rs::external_document_refuses_every_local_disk_method`; `vr-ide/tests/remote_guard.rs::remote_guard_mixed_window_sweep`, `remote_guard_save_all_with_focus_on_other_place` |
| SEC-S2 cross-place keys (blocker) | mitigated | explorer maps, git marks, document lookup, watch events, recovery entries and result rows are keyed by `At`; recovery names carry a place prefix (host and install id) for SSH | `vr-ide/src/recovery.rs::recovery_same_path_two_places_two_files`, `recovery_server_buffer_named_with_place_prefix`; `explorer_tests.rs::same_path_two_sections_separate_state`; `remote_file_tests.rs::same_path_two_places_two_tabs_saves_each_place`; `explorer_tests.rs::paste_across_places_refused` |
| SEC-S3 local-only features (blocker) | mitigated | `place_table.rs`: every command and slash command has a row (`Any`, `Placed` or `LocalOnly`); `LocalOnly` is refused while an SSH place is active; a missing row is a test failure | `vr-ide/src/place_tests.rs::local_only_refused_when_ssh_active` |
| SEC-S4 lifetime (blocker; the user's own ControlPath is exempt by design, plan m1) | mitigated | `disconnect_place` ends one place only: its supervisor, helper, watches, `ssh -O exit` only when vr-ide owns the master, then its login process | `remote_lifecycle_tests.rs::disconnect_one_of_two_hosts_leaves_other`, `user_controlpath_no_o_exit` |
| SEC-S5 restore | mitigated | `--session` restores each `[[ssh]]` entry as a disconnected section; nothing is spawned or read locally until the user presses Enter on the header | `vr-ide/src/session_tests.rs::ssh_restored_disconnected_no_spawn`, `missing_server_folder_shown_missing`, `old_remote_section_migrates` |
| SEC-S6 spawn cwd (blocker) | mitigated | a plain `ssh` tab takes its folder from a LOCAL file or LOCAL folder only (`commands/ssh.rs::active_base`); a server terminal starts in its own place's folder | `remote_guard.rs::remote_guard_spawn_cwd_per_place`; `ssh_tests.rs::ssh_base_ignores_server_doc` |
| SEC-S7 master isolation | mitigated | one live place per target (`remote/mod.rs::start`, `live_place_of`); each place owns its own master and socket | `remote_connect_wiring_tests.rs::same_target_twice_refused`; `remote_lifecycle_tests.rs::disconnect_one_of_two_hosts_leaves_other` |
| SEC-S8 displayed names | mitigated | the section header shows only the validated target (`section_title`), sanitized; no server text | `explorer_tests.rs::section_header_validated_target_only` |
| SEC-S9 defence in depth lost (blocker for the master merge) | mitigated, with one residual note | the three replacements passed on the merge candidate: the source audit (`place_audit_tests.rs`: every local call marked `local`, `guarded` or `own-place`), the `PlaceFs` mismatch trap (panics in guard tests), and the mixed-window sweep. Residual: the mismatch trap and the sweep run in tests only; in production a wrong path is stopped by the typed APIs alone, which is why S1 carries the compile_fail doctests | `place_audit_tests.rs::place_audit_every_audited_line_is_marked`, `place_audit_marked_rows_match_the_marked_lines`, `place_audit_at_on_lines_and_own_place_marks_match`; `remote_guard.rs::remote_guard_mixed_window_sweep`, `remote_guard_mixed_alarms_catch_faults`, `remote_guard_mismatch_trap_reports_a_path_handed_to_another_place` |

Open: none of S1..S9. Documentation follows the code: `docs/remote.md` ("One window, several places", "Security notes") and README "Remote workspace over SSH"; D126/D215 (forget never touches `~/.ssh`) is stated in `docs/remote.md` and in the forget question.

## Amendment (2026-11-29, FR-14) to SEC-R29 / SEC-R21
- Stream credit now applies in both directions: output (existing) and PTY input (`InputCredit`, kind 10, PROTO 2). A client sending past its input credit gets Busy and the session closes; a helper granting on a non-PTY stream or above the initial credit is a violation that closes the session.
