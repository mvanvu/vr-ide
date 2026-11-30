# Research — remote workspace over SSH (2026-11-28)

Inputs: `00_research/technical.md`, `00_research/risk.md`, decisions D9–D12, `project-profile.md`
(rust cargo workspace, max_agents 5, per-crate test isolation). "(inferred)" = reasoning, no source read.

## Request
Let a vr-ide window open folders on a remote Linux host the way VS Code Remote-SSH does (D9): on
connect, vr-ide copies a small helper to `~/.vr-ide-server/<version>/`, verifies its checksum, never
uses sudo and reuses it when the same version is already there (D10). The helper is then run over the
user's system ssh, and the local window drives it for the explorer, edit/save, terminals, AI agents, search
and git. One window is one place: either all local folders or all folders of one server, and the title shows `[SSH: host]`
(D11). If ssh drops, tabs keep their unsaved text in memory, the status shows "disconnected" and vr-ide
reconnects on its own. After reconnecting, saves work as usual, with a check for changes made on disk (D12).

## What the repo has / lacks
Has:
- `crates/vr-ide/src/ssh/{args,config,recent,mod}.rs` + `commands/ssh.rs`: `/ssh` starts system `ssh`
  in a terminal tab. It parses `~/.ssh/config` (and uses `ssh -G`), adds a LocalCommand login marker and forces `-o ControlMaster=no`. It has
  hardening rules: absolute-PATH ssh only, no shell strings, no auto-run of ProxyCommand/LocalCommand, recent file 0600.
- `crates/vr-git/src/cmd.rs`: one choke point `Git::run/run_ok` with `Limits`, so git calls are easy to forward.
- `crates/vr-term/src/terminal.rs`: `Terminal::spawn_with` (l.246). The PTY master/reader/writer can be swapped for a channel while the
  emulator stays local.
- `crates/vr-ide/src/{recovery,session}.rs`: local store for unsaved text, which reconnect can reuse.
- Traits Clock, Clipboard, Trash (`vr-fs/src/ops.rs:243`), ProcSource, Frontend, WindowOps. Deps already
  in the workspace: notify 9.0.0, notify-debouncer-full 0.8.0, ignore 0.4.35, serde/serde_json, portable-pty =0.9.0.
- `vr-ide` features `window` / `login-window` can be turned off, so a TUI/headless build without GTK/webkit is
  possible (inferred: a musl build of it has not been tried).
Missing:
- No filesystem or process abstraction. Rough grep counts of `std::fs` and process calls outside tests: vr-core ~281/3, vr-fs ~69/5,
  vr-search ~81/2, vr-git 6/2, vr-ide ~298/~34. That is **~735 fs + ~46 process call sites (~780)**, counting imports and comments. Many
  are local-only (config, recovery, state dir) and stay as they are. The share that must go remote is unknown, maybe 30–40% (inferred).
- No wire protocol, no helper binary, no install/handshake, no reconnect state machine, no remote watcher.
- Only the `x86_64-unknown-linux-gnu` target is installed. There is no musl target and no cross toolchain.

## References (from the lens notes, all read/searched 2026-11-28)
- Zed remote dev https://zed.dev/docs/remote-development: helper in `~/.zed_server/`, exact version match,
  upload over ssh as a fallback, one ControlMaster per project, proxy+daemon so PTYs survive a drop, unsaved text kept locally.
- VS Code Remote-SSH https://code.visualstudio.com/docs/remote/ssh: the remote downloads the server, with a local download
  as fallback. It needs glibc 2.17+ (no Alpine). Its troubleshooting page warns that a localhost TCP port is open to other users on shared hosts.
- JetBrains Gateway FAQ (help/rust/2025.3): a full headless IDE backend, heavyweight.
- distant 0.17 README (docs.rs): a Rust binary that is both client and server, launched over SSH. Alpha, used as a pattern only.
- MIT TIG VS Code note https://tig.csail.mit.edu/network-wireless/vscode/: no /tmp or shared install dir, AFS/NFS is slow.
- crates.io API: postcard 1.2.0, sha2 0.11.2, cargo-zigbuild 0.24.1 (2026-11-04, needs zig); `cross` 0.2.5 is stale (2023).

## Shared core in every option (inferred design from technical §3–4, risk A–F)
Transport: stdio of `ssh <host> sh -c 'exec ~/.vr-ide-server/<v>/vr-server --stdio'`, with no listening socket (A5). A random
sentinel comes before the length-prefixed frames, which protects against banners and MOTD (B3). Channels: rpc, pty-N, watch, agent-N, with PTY frames
sent first. Handshake: proto+helper version, arch, install id, used to fence the host on reconnect (A8, G2). Install: `uname -sm`
probe, upload to a 0700 dir under a temp name, sha256 checked against the hash baked into the app, then an atomic rename (A1–A4). Save:
compare-and-swap on a version token with idempotent save ids, written through a temp file, fsync and rename (D1–D4). Paths resolve beneath a root fd (C1/C2). Heartbeat (D7);
the helper kills process groups on stdin EOF after a grace period (E1/E3).

## Options
Rough sizing: a task is one dev pass + review + qc. With per-crate isolation, 5 agents run about 2–3 dev lanes, which works out to ~1.5–2 h of
wall time per task per lane, and longer for protocol and security tasks. These are estimates.

### 1. Full backend trait refactor
- Core: a `Backend { fs, search, git, term, watch, proc }` trait set across vr-core/vr-fs/vr-search/vr-git/vr-term/vr-ide,
  with a `Local` impl (current code moved behind the traits) and a `Remote(Client)` impl. New crates `vr-proto` + `vr-server`. Every remote-relevant
  call site of the ~780 is moved behind the trait.
- Expected: install/handshake, reconnect + CAS save, remote watcher, `[SSH: host]` title/status, quit guard for remote processes.
- Optional: daemon mode so PTYs survive a drop (6 tasks), macOS server (4), prune command (1), OSC 52 confirm (1).
- Pros: one code path, no "not available remotely" holes, and later features become remote-capable automatically.
- Cons: the biggest diff. It touches nearly every crate, and the many cross-crate tasks serialise the lanes.
- Risks: regressions in local behaviour across the ~780 sites, merge conflicts, a long time before anything works end to end.
- Size: ~45–55 tasks, ~90–110 h agent time, ~35–45 h wall.

### 2. Phased: helper-first vertical slice, then widen — **Recommended**
- Core (phase 1): `vr-proto` + `vr-server`; install/handshake. A narrow `WorkspaceFs` trait used only by the explorer, file
  open/save and the watcher. Remote terminals and AI agents run as PTYs on the server. Search and git run on the server through
  the helper (git through the `Git::run` choke point; search through `ignore` walk + matcher inside the helper, streamed with caps). Reconnect with
  in-memory buffers + CAS save, `[SSH: host]`. Local-only code paths (e.g. replace-in-files, file index, trash, monitor) refuse in
  a remote window with a notice instead of silently touching local disk (protects D11).
- Expected: localhost sshd integration test with a killed link (G4), frame decoder fuzz (A7), quit-guard text.
- Optional: phase 2 moves the refused paths behind traits (10–14 tasks), daemon mode (6), macOS server (4), prune (1).
- Pros: usable end to end early, and the remote-relevant call sites are found by use rather than up front. Most of the ~780 sites stay
  untouched, so local risk is low, and it reuses existing seams (git choke point, `spawn_with`, recovery).
- Cons: two code paths for a while, and some features stay unavailable remotely until phase 2.
- Risks: a refusal guard that misses a local path, which would write to the local disk inside a remote window. Mitigation: route the guard through one
  place-check helper and test every command with a remote place. Search parity with local is not exact.
- Size: phase 1 ~24–30 tasks, ~50–60 h agent time, ~18–24 h wall. Phase 2 adds ~12–16 tasks.

### 3. Helper = the vr-ide binary in a headless server mode
- Core: `vr-ide --server --stdio` built with `--no-default-features` (no window/webview). It reuses the vr-ide internals for fs,
  search, git and PTY directly, and the client side is the same as in option 2.
- Expected / optional: as in option 2; it saves the separate `vr-server` crate (~3–4 tasks).
- Pros: one artifact, server and client logic cannot drift, and less new code.
- Cons: the helper is large (the whole editor plus syntax grammars; inferred: tens of MB, which slows the first upload on slow links). vr-ide is
  organised around the UI, so headless use needs untangling from `App` state anyway. The attack surface is bigger.
- Risks: a static musl build of the full crate graph (tree-sitter C code, alacritty, portable-pty) has not been tried and may fail.
  Each app release forces a re-upload.
- Size: ~22–28 tasks, ~45–55 h agent time, ~16–22 h wall, plus unknown time if the musl build fights back.

### 4. Option 2 with a Zed-style persistent daemon from day one
- Core: as option 2, but the helper splits into a proxy (stdio) and a daemon that owns PTYs/agents over a 0700 unix socket,
  so terminals and agents survive an ssh drop (E2).
- Pros: the best reconnect experience, and long agent runs keep going.
- Cons: stale-daemon, version-mix and socket-permission work. It also goes beyond D12, which only asks for unsaved text to survive.
- Risks: silent daemons spending tokens or CPU on shared hosts (E3), and a larger security review.
- Size: ~32–38 tasks, ~65–80 h agent time, ~24–30 h wall.

## Open question: ControlMaster (risk G1)
Today the rule forces `ControlMaster=no`. Probe, upload, the RPC channel and the terminals would each authenticate again,
which means repeated 2FA. **Proposed default:** in remote windows only, use vr-ide's own master: `-o ControlMaster=auto
-o ControlPath=<state dir>/cm/<short hash>` (dir 0700, path under ~100 bytes for sun_path) with `ControlPersist` tied to the window,
closed with `ssh -O exit` when the window closes. The first login stays in the visible terminal so prompts are shown by ssh (B4). `/ssh`
plain tabs keep `ControlMaster=no`. The residual risk (same-uid programs can open channels on the socket) is already in the threat model as A6.
If the user has their own ControlPath in ssh config, it is respected and not overridden (inferred).

## Other open questions (proposed defaults)
- Does the server need git? Yes: git is not bundled. Without `git` on PATH, the git views show "git not found on server" and the rest still works.
- Which server archs? Linux x86_64 + aarch64, static musl. Other OS/arch combinations get a clear "unsupported <triple>" message and no upload (B2).
- Helper binaries embedded in the app, or shipped beside it? **Beside** (`<install>/share/vr-ide/server/<triple>/vr-server`, hashes
  compiled into the app). That keeps the editor binary small. Embedding stays available as a fallback if the packaging step is a problem (inferred: embedding ~2× size).
- Cross toolchain: `cargo-zigbuild` 0.24.1 + zig + `rustup target add x86_64/aarch64-unknown-linux-musl`. This is a one-time install the user
  must approve. Without it, only an x86_64 helper is built (musl target via rustup) and aarch64 is deferred.
- Processes on drop (E2): kill process groups 60 s after EOF, so a quick reconnect keeps terminals. Option 4 changes this.
- Credentials for claude/codex on the server (E4): never copied. The user logs in on the server.
- Symlinks leaving the root (C2): reads ask once and writes are refused.
- Remote helper install dir override (B1): a config setting with no /tmp fallback.
