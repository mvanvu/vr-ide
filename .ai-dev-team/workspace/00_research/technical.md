# Technical lens: remote workspace over SSH (read 2026-11-28; time-boxed, partial)

## 1. Repo seams (counts are non-test `std::fs` / `Command::new|std::process` greps, rough, include comments/imports)
| Layer | fs | proc | Seam today |
|---|---|---|---|
| vr-core (`crates/vr-core/src`) | ~281 | 3 | Buffer/History pure (good); uses `notify`+debouncer (watching); fs hits are mostly doc-io/recovery; no IO trait |
| vr-fs (`crates/vr-fs/src/{tree,ops,file_index}.rs`) | ~69 | 5 | Only `Trash` trait (ops.rs:243). Tree/ops/index call std::fs directly -> needs a new `Fs` trait |
| vr-search (`project.rs`, `find.rs`, `replace.rs`) | ~81 | 2 | `ignore::WalkBuilder` walking local disk; no seam. Remote: run search ON the server (helper) and stream hits |
| vr-git (`cmd.rs`, `worker.rs`, `repo.rs`) | 6 | 2 | Already shells out to `git` through one choke point `Git::run/run_ok` with `Limits` -> best seam: run same command in helper |
| vr-term (`terminal.rs`) | 0 | 0 | `portable_pty` + `alacritty_terminal`; `Terminal::spawn_with` (l.246). Seam: swap PTY master/reader/writer for a channel; emulator stays local |
| vr-ide (`src/`) | ~298 | ~34 | `ai/spawn.rs`, `ai/changes.rs`, `workspace.rs`, `session.rs`, `recovery.rs`, `commands/*` call fs/process directly; many files. `ssh/` (args, config, recent, mod) + `commands/ssh.rs` = existing /ssh: just starts system `ssh` in a terminal tab, parses ~/.ssh/config, login marker via LocalCommand. No remote backend. |
Existing traits: Clock, Clipboard, Trash, ProcSource (monitor), Frontend, WindowOps. No filesystem/process abstraction. Workspace deps already: notify 9.0.0, notify-debouncer-full 0.8.0, ignore 0.4.35, serde 1.0.229, serde_json 1.0.154, portable-pty =0.9.0, alacritty_terminal =0.26.0, rustix 1.1.6 (Cargo.toml). Only host target installed: x86_64-unknown-linux-gnu (no musl target).
Reading: layers with seam-ish: git (choke point), term (spawn_with), recovery/session (local unsaved-text store, reusable for reconnect). No seam: vr-fs, vr-search, vr-core watcher, ai spawn, vr-ide direct fs.

## 2. How others do it
- Zed (https://zed.dev/docs/remote-development, 2026-11-28): server under `~/.zed_server/zed-remote-server-{channel}-{version}`; version must match client exactly; downloaded by remote, or `upload_binary_over_ssh` uploads from local; shells out to local `ssh`, one ControlMaster per project multiplexing protocol, terminals, tasks; server runs in proxy mode that starts/reattaches to a daemon; unsaved changes persisted locally and restored on reconnect; Linux x86_64/arm64, musl/static builds for manual; large dirs (>100k files) weak. Arch detection not documented there (inferred: `uname -sm` over ssh).
- VS Code Remote-SSH (https://code.visualstudio.com/docs/remote/ssh, 2026-11-28): server installed by remote download, falls back to local download + transfer (`remote.SSH.localServerDownload`); all traffic inside the SSH tunnel, port forwarding for apps; needs bash, tar, curl/wget, glibc 2.17+; Alpine/non-glibc unsupported (a static musl helper would avoid this limit - inferred). ControlMaster/stdio not covered by page.
- JetBrains Gateway (https://www.jetbrains.com/help/rust/2025.3/faq-about-remote-development.html, 2026-11-28): full headless IDE backend on host, client downloaded to match; TLS inside SSH tunnel; heavyweight; reconnect not described.
- distant (https://docs.rs/crate/distant/0.17.0/source/README.md, search result 2026-11-28; not fetched in depth): Rust, single binary is client+server, `launch` over SSH starts server on host; alpha. Pattern reference only.

## 3. Approaches
A. stdio of `ssh host ~/.vr-ide-server/<v>/vr-server --stdio`: one process, one framed bidirectional stream, we multiplex channels ourselves (id per request/PTY/search/watch). Simple, no ports, works with ProxyJump/agent/config. Drop = process dies => reconnect rebuilds state. (recommended)
B. Forwarded unix socket/TCP (`-L`): helper as daemon; survives drops (PTYs live on); more moving parts (socket perms, stale daemon, version mix). Optional phase 2 (Zed-like daemon).
C. SSH subsystem/sftp only: no search/git/PTY help; rejected.
D. Per-op `ssh host cmd` with ControlMaster: spawn cost, no streaming watch; fine only as bootstrap probe (`uname -sm`, version check, upload).
Use `-o ControlMaster=auto -o ControlPersist=…  -o ControlPath=<state dir short path>` so bootstrap probe, upload (`ssh host 'cat > tmp'` or `scp`/`sftp`) and the stdio run share one auth (prompts must reach UI: reuse existing login-marker/pty tab idea or `SSH_ASKPASS`; inferred).

## 4. Recommended architecture (inferred design)
- New crate `vr-proto` (request/response/event enums, frame codec, version constant) + new bin crate `vr-server` (helper; deps: vr-fs, vr-search, vr-git, vr-term PTY half, notify). Extract traits in vr-ide: `Workspace backend { fs, search, git, term, watch, proc }`, with `Local` impl = current code and `Remote(Client)` impl.
- Wire: length-prefixed frames, request id + channel id; channels: rpc (fs/git/search), pty-N (raw bytes + resize), watch, agent-N (a PTY running claude on server). Separate big payloads (file read) in chunks to avoid head-of-line blocking of PTY output; prioritise PTY frames (inferred).
- Handshake: hello{proto_version, helper_version, os, arch, home}; mismatch => re-upload. Helper dir `~/.vr-ide-server/<version>/` ; upload to temp name, sha256 verify on server (`sha256sum`) vs embedded hash, chmod +x, atomic rename; no sudo. Arch via `uname -sm` -> x86_64/aarch64 linux musl static binaries embedded in or fetched next to the editor (embedding adds ~size x2 to editor; alternative: ship in release archive - decision for planner).
- Reconnect: client keeps local buffers (existing recovery.rs/session.rs), shows "disconnected", retries ssh, on success re-handshake, reopen watches, revalidate open files by mtime/hash, saves blocked until revalidated; PTYs/agents die with stdio unless daemon mode (B) -> phase 2.
- Watch: helper runs notify, debounced, pushes events; large trees: cap/poll fallback.
- Keepalive: `ServerAliveInterval`, heartbeat frames.

## 5. Crates (versions read from crates.io API 2026-11-28 unless noted)
- serde 1.0.229, serde_json 1.0.154 (already in workspace): JSON lines easiest to debug; schema-ful.
- postcard: stable 1.2.0 (2.0.0-rc.1 exists) https://crates.io/api/v1/crates?q=postcard - compact binary; bincode/rmp-serde alternatives not checked.
- Framing: hand-rolled u32 length + payload (or tokio-util codec if async; project appears thread-based - inferred, not verified).
- PTY on server: portable-pty =0.9.0 (already used by vr-term); rustix 1.1.6.
- Watching: notify 9.0.0 + notify-debouncer-full 0.8.0 (workspace pins).
- Walk: ignore 0.4.35. Hash: sha2 0.11.2 (https://crates.io/api/v1/crates/sha2).
- Cross build static: targets `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` (rustup target add). cargo-zigbuild 0.24.1 (updated 2026-11-04; https://crates.io/api/v1/crates/cargo-zigbuild) needs zig; `cross` crates.io last release 0.2.5 (2023-02, stale; git version used in practice - inferred) needs docker/podman. Risk to verify: musl allocator perf, portable-pty/alacritty on musl (not verified), git is NOT bundled: server must have `git` and a login shell.
- Searches not done (time): authoritative zed remote_server source, distant ControlMaster details, zigbuild+portable-pty musl check.
