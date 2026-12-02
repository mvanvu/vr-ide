# Threat model: RA, remote access between the user's own machines over Tailscale

Inputs: `01_spec-ra.md` (items 1–7, AC-RA1..AC-RA9 as of D165), D163, D164, D165,
`02_threat-model-remote.md` (SEC-R1..R29, built on here and unchanged), `user-rules.md` (USER-4,
USER-13), D125. Code read only for seams: `crates/vr-remote/src/ssh/argv.rs` (`FORBIDDEN`, `login`,
`channel`), `crates/vr-config/src/settings.rs` (field list), `crates/vr-config/defaults/languages.toml`
(`lsp` argv), `crates/vr-ide/src/orch/mcp.rs` (a same-uid unix socket exists). No plan exists yet.
Component names are proposals.

Setting: machine A runs vr-ide with "Share this machine" on. That vr-ide process hosts an SSH server on
A's Tailscale address. Machine B connects through the unchanged SSH-workspace path (system `ssh` +
ControlMaster + `vr-server` helper on A; item 7, AC-RA9).

**Access rule (D164, D165): the only authorization is A's own `tailscale whois` of the TCP peer address
at connection time. If it returns "same Tailscale login, not tagged, not shared-in", the connection is
accepted. There is no pairing, no code, no prompt and no stored key list. B's SSH key is transport only.**

This is vr-ide's first network listener. The earlier "no public flow" (SEC-R4) no longer holds on A.

## What D165 changes in the security argument
- The credential is no longer a key file. It is **"any process, of any Unix user, on any node owned by
  the user's Tailscale login"**. That includes forgotten old laptops, phones, a shared family desktop,
  a server where the user ran `tailscale up` with their own login, and CI/containers joined with an
  auth key the user created and did not tag.
- The security of A's shell therefore equals the security of the user's Google/GitHub account, the
  Tailscale node keys of every node on that login, and every local account on those nodes.
- The SSH layer still runs, because the SSH-workspace path needs it. It proves nothing about the
  client: authentication is done before the banner by the whois gate (SEC-RA-6), and SSH auth only
  confirms the same connection (SEC-RA-10).
- B gets no authenticated proof of A's identity from a pairing. Server identity comes from Tailscale
  (A's node IP is authenticated by WireGuard on B) plus an automatic per-node host-key pin on B
  (SEC-RA-21).

## Attackers
- **TA1 other tailnet identities**: other users of a multi-user tailnet, tagged nodes, shared-in
  nodes, and users A was shared *out* to. They can route to A unless ACLs block it. Their node names
  are their own choice.
- **TA2 non-tailnet routes**: LAN and ISP CGNAT hosts (CGNAT also uses `100.64.0.0/10`) sending to A's
  tailnet IP through `eth0`. Linux accepts any local IP on any interface (weak host model). WireGuard
  authenticates the source only on `tailscale0`.
- **TA3 other local Unix users**:
  - on A: they bind ports > 1024 on A's tailnet IP (squatting), or connect from A itself, so whois
    returns "self";
  - **on B or any same-login node**: they send traffic through that node's `tailscale0`, and whois on A
    returns "that node, same login". Under D165 they get a shell on A as the user.
- **TA4 same-uid programs on any same-login node**, including the AI agents the user runs with broad
  permissions. They need no key now: `ssh -p <port> x@A` with any key works.
- **TA5 a compromised or rogue same-login node**: malware on one machine; a stolen node state file
  (`/var/lib/tailscale/tailscaled.state`, root-only) replayed elsewhere; a CI runner or container
  joined with an untagged auth key of the user.
- **TA6 a stolen login**: the attacker phishes the Google/GitHub account, or steals its session cookie,
  and runs `tailscale up` on their own machine. The new node is "same login" and reaches every machine
  that shares.
- **TA7 the Tailscale control plane / tailnet admin**: trusted for node ownership. Under D165, a
  malicious or compromised admin or control plane that assigns a node to the user's login gets a
  shell. No vr-ide key stands in the way any more.
- **TA8 vr-ide's own bugs**: a listener left after share-off, a wrong interface, a test bind in release,
  a whois result cached across connections, a sync that writes an executable setting.

## Assets
| ID | Asset |
|----|-------|
| RA-A1 | A shell as the user on A: source, `~/.ssh`, vr-ide account stores and AI tokens (`<state>/accounts`, `~/.claude`, `~/.codex`), browser profiles, vr-ide's local sockets (MCP orchestration), `SSH_AUTH_SOCK` if leaked. |
| RA-A2 | The whois decision: its input (the kernel's peer address) and its oracle (tailscaled). Under D165 this is the whole access control. |
| RA-A3 | A's host key `<state>/share/host_ed25519` and B's automatic pin of it (B's only defense against a squatter on A). |
| RA-A4 | Settings integrity on every same-login machine running vr-ide. A synced value that runs a program, changes a path or widens rights gives code execution or data loss. |
| RA-A5 | Credential confidentiality in sync: AI accounts, tokens, keys, passwords, credentials in URLs or arguments. |
| RA-A6 | Availability of A and of vr-ide's UI. |
| RA-A7 | Truthful UI: which machine is connected, the "N connected" count. |
| RA-A8 | Non-sharing users (B5): no spawn, no listener, no traffic. |

## Trust boundaries & data flows
| ID | Flow |
|----|------|
| RF-1 | Status: vr-ide → tailscaled (LocalAPI socket, or the `tailscale` CLI) → self IPs, UserID, node IDs, peers. Peer names are peer-chosen. |
| RF-2 | Share on: owner lock → host key load/create → bind on A's tailnet IPv4/IPv6 at `remote.share_port`. |
| RF-3 | Accept: TCP → local/peer address checks → **whois(peer addr) on A → same-login decision** → SSH banner, KEX, host key → SSH auth (any key, bound to this connection) → periodic re-check. |
| RF-4 | Session: exec of the SSH-workspace remote command via the user's login shell → `vr-server` helper over stdio; PTY shells; many channels per connection (ControlMaster). |
| RF-5 | Discovery on B: same-login peers from status → TCP probe of `peer:port` → `tailnet: <host>` in the picker. |
| RF-6 | Connect from B: SSH-workspace argv + vr-ide's transport key + vr-ide's own known_hosts (auto-pin per node) → RF-3/RF-4 on A. |
| RF-7 | Sync: same-login machines exchange setting items (LWW + clocks) → validation → write on the receiver. |
| RF-8 | Stop/exit/crash/Tailscale change: listener closed, sessions ended, children reaped. |

Boundaries: tailnet node ↔ WireGuard (authenticates the *node*, not the process or Unix user) ↔ A's
kernel ↔ embedded server (pre-whois bytes = untrusted) ↔ tailscaled (trusted oracle, reached through a
local socket that must be checked) ↔ accepted session (trusted for a shell, untrusted for settings). On
B, A's banner, host key, helper output and settings are untrusted input; the remote model already treats
the server as hostile (SEC-R7).

## Threats (STRIDE)
| # | Flow | Threat | Cat. | L | I | Sev. | SEC-RA |
|---|------|--------|------|---|---|------|--------|
| RT-1 | RF-2/3 | Binding the `100.x` address is not interface isolation (TA2). A CGNAT `100.64/10` address on `eth0` is taken for the tailnet address. | S/E | M | H | high | 1, 2, 3 |
| RT-2 | RF-2 | A test or debug loopback/any-address bind ships in release, or a setting picks the bind address. | E | L | H | high | 1, 4 |
| RT-3 | RF-3 | TA1 connects. A whois failure that is not handled (timeout, unknown shape, old Tailscale) fails open, or identity is decided from names. | E | M | H | **critical** | 5, 6 |
| RT-4 | RF-3 | TA3 on A connects from A's own tailnet IP (or through `tailscale serve/funnel` proxying from localhost). Whois returns "self, same login", so another local user gets a shell as the vr-ide user. | E | M | H | **critical** | 6 |
| RT-5 | RF-3 | **Whois spoof through the local oracle**: vr-ide runs a `tailscale` found on a user-writable PATH entry (`~/.local/bin`), honors `TS_SOCKET`/`--socket`, or talks to a socket at a path another user can create (rootless or userspace tailscaled under `/tmp`). A fake oracle answers "same login" for every address. | S/E | L | H | high | 25 |
| RT-6 | RF-3 | The whois result is used for the wrong connection: cached by IP across connections, looked up from an address in SSH data (user name, env, client version) instead of `accept()`, or decided once and never re-checked while the node is removed, expires or becomes tagged. | E | M | H | high | 6, 10, 19 |
| RT-7 | RF-3 | Pre-auth bugs in the SSH library (Terrapin class, unbounded packets or windows, KEX floods, compression). The whois gate runs before the banner, so only same-login nodes reach this code. | E/D | L | H | medium | 8, 9, 27 |
| RT-8 | RF-3 | Password or keyboard-interactive auth offered; the `none` method accepted; unbounded unauthenticated connections. | E/D | M | M | medium | 9, 10 |
| RT-9 | RF-3/4 | Login as `root` or another user name; vr-ide itself running as root. | E | L | H | high | 11 |
| RT-10 | RF-4 | Server widens access: `direct-tcpip`/`tcpip-forward`/`direct-streamlocal` (A's localhost services and vr-ide's MCP socket), agent forwarding, X11, `sftp`/subsystems, `env` (`LD_PRELOAD`, `BASH_ENV`). | E | M | H | high | 12 |
| RT-11 | RF-4 | Session inherits vr-ide's environment: `SSH_AUTH_SOCK` (hop onward with A's agent), `CLAUDE_CONFIG_DIR`, API keys, vr-team variables, `DISPLAY`/`DBUS_SESSION_BUS_ADDRESS`. | I/E | H | H | high | 13 |
| RT-12 | RF-4 | Exec semantics differ from sshd. The SEC-R3 quoting, the SEC-R5 sentinel and SEC-R20 EOF-driven cleanup break; orphaned agents keep spending tokens. | T/D | M | M | medium | 14, 15 |
| RT-13 | RF-8 | After a crash, shells, helpers and agents survive (`setsid`, PDEATHSIG fired by a tokio worker thread exiting). AC-RA2 fails. | D | H | M | medium | 16 |
| RT-14 | RF-2/8 | Start/stop race: a fast toggle, a stop while the bind is in flight, two vr-ide processes, an accept racing a stop. `SO_REUSEPORT` lets another same-uid socket share the port. | T/E | M | H | high | 17, 18 |
| RT-15 | RF-1/2/8 | Address or identity change: `tailscale down/up`, `tailscale switch` to another account or tailnet, re-auth, IP change, a CGNAT address appearing. | S/E | M | H | high | 2, 19 |
| RT-16 | RF-2/6 | **Squatter on A** (TA3 binds the port first, or after a crash). With no pairing, B's first connection auto-trusts the squatter's host key. Later, B's sessions go to it: fake terminals capture typed secrets (sudo passwords), saved code leaks, synced settings flow both ways. A silent fallback port helps the squatter. | S/I | L | H | high | 20, 21, 33 |
| RT-17 | RF-5/6 | B connects or syncs to a node of another login: a host name like A's, a stale IP, or a peer that fails the filter but answers the probe. | S/I | M | M | medium | 5, 21, 26 |
| RT-18 | RF-1/5 | Status output trusted: peer-chosen names with control or BIDI characters; names used as identity; huge output or a hung CLI. | S/D | M | M | medium | 25 |
| RT-19 | RF-5 | Discovery port-scans other users' machines in a company tailnet; unbounded probes. | D/I | M | L | low | 26 |
| RT-20 | RF-2 | Key files world-readable, written through a symlink, created from a weak RNG, or raced by two processes. | I/T | L | M | medium | 28 |
| RT-21 | RF-6 | B's connect uses the user's `~/.ssh/config` (`Host * ForwardAgent yes`, `ProxyCommand`) and known_hosts, prompts for TOFU, or keys host trust by IP. vr-ide needs `UserKnownHostsFile`, which `FORBIDDEN` bans. | S/I | M | M | medium | 30 |
| RT-22 | RF-4 | Exposure to the remote user: a full shell reads A's AI tokens and account stores and drives A's vr-ide through its MCP socket. Under D165 this applies to every process on every same-login node (TA3–TA6). | I | H | H | high | 31, 32 |
| RT-23 | RF-7 | Sync injection: execution-bearing or rights-widening settings (`ai_tools[].command/args`, `lsp` argv, `plugin_*`, `remote.*` incl. `share_on`, `team.*`, `cleanup.*`, `ai_edit_all_workspaces`, `ai_auto_switch_prompt`, SSH hosts with `-o ProxyCommand`/`-F`, theme `../`, unknown keybinding commands). Under D165 any same-login node, or the squatter in RT-16, is a sender, so one compromised node spreads code execution to every machine. | E/T | M | H | high | 33, 34 |
| RT-24 | RF-7 | Sync leakage: payload built by subtraction carries `ai_tools` args with API keys, `plugin_repo` URLs with `token@`, `-i` key paths, account fields; the conflict log holds values. Receivers include any same-login node and the squatter. | I | M | H | high | 35, 36 |
| RT-25 | RF-7 | LWW abuse: a future clock wins forever, replayed old items, echo storms, torn writes, local-only sections overwritten. | T/D | M | M | medium | 37 |
| RT-26 | all | DoS: connection or channel floods, whois per connection, sync size/frequency, a hung tailscaled blocking the UI thread. | D | M | M | medium | 9, 15, 25, 27, 38 |
| RT-27 | all | Unnoticed use: a forgotten node connects at 03:00 and nobody sees it; logs leak data. | R/I | H | M | medium | 31, 39 |
| RT-28 | RF-3 | No revocation: with no list, the user cannot block one machine except by removing it from the tailnet. Removal does not end its live sessions. | E | M | M | medium | 19, 40 |
| RT-29 | — | B5 broken: a `tailscale` spawn, probe or listener for users who never share. | I/D | M | L | low | 41 |

## Automated abuse (scrapers, bots, AI crawlers/agents)
| Flow | Applies? | Note |
|------|----------|------|
| RF-3 accept | Yes (tailnet-scoped) | Scanners on other users' nodes are dropped before the banner (SEC-RA-6). A worm or AI agent on any same-login node is **accepted by design** (D165). Bounded only by the caps (SEC-RA-9/15), visibility (SEC-RA-31) and the block list option (SEC-RA-40). |
| RF-7 sync | Yes | An automated same-login sender can only touch the inert allowlist (SEC-RA-33). |

## Security requirements for implementation

"Blocker" means the task that introduces the component ships the requirement and its test in the same
merge. Test seams: a `Whois` trait (fake answers per address), an `AddrSource` trait, a fake
tailscaled LocalAPI socket (owned by the test uid only under the test feature), a clock seam. A
loopback bind exists only under `#[cfg(test)]` or a test-only cargo feature (SEC-RA-4).

### Listener, binding
- **SEC-RA-1 (bind only verified tailnet addresses) — blocker.** Share-on binds exactly the addresses in
  `Self.TailscaleIPs` that are assigned to tailscaled's tun interface (address → interface lookup, device
  type `tun`). It never binds a `100.64/10` address on another interface. No tun interface
  (userspace-networking mode, logged out, stopped) → refuse with a fixed notice; nothing listens.
  IPv6 sockets set `IPV6_V6ONLY`. No wildcard; no setting or env var chooses the address. Each socket
  also sets `SO_BINDTODEVICE` where the kernel allows it unprivileged (Linux ≥ 5.7; uncertain elsewhere).
  If the kernel refuses, the listener continues and relies on SEC-RA-3/6.
  Verify: AddrSource fake with the IP on `eth0` → refused. `ss -ltn` after share-on lists only tailnet
  addresses (AC-RA1). Grep the share crate for `0.0.0.0`/`::`/`UNSPECIFIED` outside tests → none.
- **SEC-RA-2 (re-verify on change) — blocker.** Netlink address events, plus a status poll ≤ 1 per
  30 s while sharing, re-run SEC-RA-1 and the self identity check (UserID, tailnet, node ID). On a
  change, the listener closes at once. On an identity or tailnet change, all sessions end and the state
  becomes "paused: Tailscale changed" until SEC-RA-1 passes again. Debounce 2 s.
  Verify: fake IP flip → old socket gone, new one after the debounce. Fake account switch → sessions
  closed, paused.
- **SEC-RA-3 (per-connection local address) — blocker.** An accepted socket whose `getsockname` is not
  a current verified address is closed before any byte.
- **SEC-RA-4 (no non-tailnet bind in release) — blocker.** The AC-RA9 suites' loopback bind sits behind
  `#[cfg(any(test, feature = "share-test-bind"))]`. The release profile never enables the feature, and
  CI checks it (`cargo tree -e features`). A compile test checks that `bind_any` is absent without the
  feature.

### The access decision (D164/D165)
- **SEC-RA-5 (one same-login predicate, stable fields, fail closed) — blocker.** `same_login(node)` is
  true only when all hold:
  - node owner `UserID` == self `UserID` (numeric; not the login name, display name or host name);
  - `Tags` is empty;
  - the node is not shared-in or a sharee (`ShareeNode` false, the node is in the current tailnet);
  - the node is not expired (node key expiry in the past → false);
  - the node ID and UserID are present.
  Any missing or unknown field → false. One function in code (USER-13) serves discovery on B, the
  target check on B and the gate on A.
  Verify: table test over canned whois/status: other user, tagged, shared-in, sharee, expired, missing
  UserID, a host name equal to A's own with another UserID → false. Same-login, untagged → true.
- **SEC-RA-6 (whois gate before the banner) — blocker.** For each `accept()`, before any SSH byte is
  sent, the server takes the kernel peer address of *that* socket and refuses (close, no banner) when:
  (a) the address is outside `100.64.0.0/10` and `fd7a:115c:a1e0::/48`;
  (b) it is one of A's own addresses or loopback (TA3 on A; `tailscale serve/funnel` proxying);
  (c) whois of that exact `ip:port` fails, times out (2 s), returns an unknown shape, or `same_login`
  is false.
  The result (node ID, UserID, node key) is stored in the per-connection handler instance. It is never
  shared by IP across connections and never looked up from anything the client sends. Whois
  unavailable → refuse (fail closed). AC-RA4: "refused before any channel opens" holds because nothing
  is sent before the decision.
  Verify: fake whois for other user, tagged, shared-in, expired, timeout, garbage → TCP closed with zero
  bytes read by the client. Connect from A's own tailnet IP → closed. Two connections from one IP with
  different fake answers → each decided by its own lookup.
- **SEC-RA-7 (minimal pre-auth surface) — non-blocker.** Banner `SSH-2.0-vr-ide` with no library or
  version suffix. Disconnects before auth carry no reason text.
- **SEC-RA-10 (SSH auth: any key, bound to the gated connection) — blocker.** SSH authentication adds no
  authorization (D165) but is still run so OpenSSH clients behave normally and the log has a key
  fingerprint.
  - Only `publickey` is advertised (no `password`, `keyboard-interactive`, `hostbased`, `none`).
  - Any `ssh-ed25519` key is accepted **only after the library has verified the signature over this
    session ID** (so the client holds the key for this connection).
  - Auth succeeds only when the connection's SEC-RA-6 result exists and a second whois at auth time
    returns the same node ID and node key. Anything else → disconnect.
  - At most 3 key offers per connection.
  - A peer address refused 5 times in 10 min by the gate is dropped at accept for 10 min.
  Verify: `-o PreferredAuthentications=password` → rejected with no prompt (AC-RA3). Unsigned key probe
  → no success. The fake whois changes the node between accept and auth → disconnect. Any fresh key from
  a same-login node → success (AC-RA4).
- **SEC-RA-19 (continuous authorization) — blocker.** While a connection lives, A re-runs whois for it
  every 60 s and on every SEC-RA-2 event. A node that is gone, expired, tagged, of another UserID or
  with a new node key → the connection and its process groups end (SEC-RA-16). This is the only
  revocation D165 leaves: removing a machine from the tailnet ends its sessions within 60 s.
  Verify: fake whois flips to "tagged" → connection closed within 60 s (fake clock), processes gone after
  SEC-RA-16.
- **SEC-RA-25 (the whois oracle is the real tailscaled) — blocker.**
  - The gate uses the LocalAPI over the system socket only (`/run/tailscale/tailscaled.sock`, or
    `/var/run/tailscale/tailscaled.sock` as a fallback).
  - The socket is checked with `lstat` (socket, not symlink, owner root, parent dir root-owned and not
    group/other-writable) and with `SO_PEERCRED` uid == 0 on the connection.
  - `TS_SOCKET` and every env/flag override are ignored.
  - The `tailscale` CLI is never used for the gate. It may serve only the panel's display, resolved
    from root-owned absolute directories (`/usr/bin`, `/usr/sbin`, `/usr/local/bin` when root-owned),
    with `env_clear`, a 5 s timeout and an 8 MiB output cap.
  - Rootless or userspace tailscaled (socket not root-owned) → sharing refused with a notice.
  - Parsing is typed serde: unknown fields ignored, missing identity fields → refuse, no `unwrap` on
    its data, never on the UI thread.
  - Displayed names are sanitized and capped at 63 characters.
  - A minimum Tailscale version that serves whois to non-root users is checked. Which version that is,
    is uncertain; the planner verifies it.
  Verify: a fake socket at the path owned by the test uid → share refused (in the release-path test, the
  seam is off). `~/.local/bin/tailscale` returning "same login" → not consulted by the gate.
  `TS_SOCKET=/tmp/x` → ignored. LocalAPI that hangs → refuse at 2 s, UI responsive.

### SSH transport, sessions
- **SEC-RA-8 (algorithms, library posture) — blocker.**
  - The library version is pinned, and `cargo audit`/`cargo deny` run in CI.
  - Strict KEX (Terrapin, CVE-2023-48795) is on.
  - KEX: `curve25519-sha256` (plus `mlkem768x25519-sha256` if supported).
  - Host and user keys: `ssh-ed25519` only.
  - Ciphers: `chacha20-poly1305@openssh.com`, `aes256-gcm@openssh.com`.
  - Not offered: CBC, SHA-1 KEX or signatures, compression.
  Verify: `ssh` with `-o Ciphers=aes128-cbc`, `KexAlgorithms=diffie-hellman-group14-sha1`,
  `HostKeyAlgorithms=ssh-rsa`, `Compression=yes` → fails or no compression.
- **SEC-RA-9 (pre-auth caps) — blocker.**
  - Login grace 10 s.
  - Unauthenticated connections: ≤ 4 in total and ≤ 2 per address (counted from accept, so whois
    lookups are bounded too).
  - Max packet 256 KiB.
  - Rekey ≤ 1 per 10 s.
  - Read buffers bounded.
  Verify: 10 idle connects → 4 get past accept. Idle connection closed at 10 s. Proptest of transport
  bytes → no panic, bounded memory.
- **SEC-RA-11 (no root, one user) — blocker.** Share-on refuses when `getuid()` or `geteuid()` is 0 or
  they differ. Auth refuses any SSH user name other than A's own login from `getpwuid` (so `root` too).
  The shell is `pw_shell` (fallback `/bin/sh`).
- **SEC-RA-12 (deny-by-default handler) — blocker.** Every handler method of the library is
  implemented explicitly.
  Allowed:
  - `session` channels;
  - on sessions: `exec`, `pty-req`, `shell`, `window-change`, `signal`, and `env` only for
    `LANG`/`LC_*`/`TERM` with values ≤ 256 bytes of `[A-Za-z0-9._@-]`;
  - global requests: `keepalive@openssh.com`, `no-more-sessions@openssh.com`.
  Refused: `direct-tcpip`, `forwarded-tcpip`, `tcpip-forward`, `cancel-tcpip-forward`,
  `direct-streamlocal@openssh.com`, `streamlocal-forward@openssh.com`, `x11-req`/`x11`,
  `auth-agent-req@openssh.com`, every `subsystem` (incl. `sftp`), every other channel type or global
  request.
  Verify: `ssh -L/-R/-D/-W/-A/-X`, `-s sftp`, `SendEnv=LD_PRELOAD`, a streamlocal forward to the MCP
  socket path → refused, with no connect/bind in the server process (spy). A test that lists the
  library's handler methods and asserts each is overridden.
- **SEC-RA-13 (clean session environment) — blocker.** Children are spawned with `env_clear()` and an
  sshd-like set:
  - `HOME`, `USER`, `LOGNAME`, `SHELL`, a default `PATH`;
  - `TERM` from `pty-req`;
  - `SSH_CONNECTION`-style variables;
  - the SEC-RA-12 allowlist.
  Never inherited: `SSH_AUTH_SOCK`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `*_API_KEY`, `*_TOKEN`, `VR_*`,
  MCP socket paths, `DISPLAY`, `WAYLAND_DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`.
  Verify: canaries in vr-ide's env → `exec env` over the share shows none.
- **SEC-RA-14 (what the SSH-workspace path needs; item 7 / AC-RA9) — blocker.**
  - `exec` runs `<pw_shell> -c <command string>` in `$HOME`, with no extra parsing by vr-ide (SEC-R3
    relies on it).
  - stdout and stderr are separate streams.
  - Channel EOF closes the child's stdin (SEC-R20 grace starts). On child exit, the server sends
    `exit-status`/`exit-signal`, then EOF and close.
  - The SSH window gives bounded backpressure (SEC-R29 end to end).
  - Many sessions per connection work (ControlMaster). A connection with no channel (`ssh -N` master)
    stays open with keepalives.
  - `pty-req` + `shell` gives a login shell (argv0 `-<shell>`) on a PTY with `setsid` and a
    controlling tty.
  - No forwarding is needed: `argv.rs::FORBIDDEN` keeps the client from asking.
  Verify: AC-RA9 suites (remote_connect*, remote_explorer, remote_file, remote_git, remote_search,
  remote_terminal, remote_ai, remote_lifecycle, `--test remote_guard`) green against the embedded server
  under the test bind. A quoted-argument exec matches OpenSSH sshd byte for byte.
- **SEC-RA-15 (session caps) — non-blocker.** Per connection: ≤ 32 channels, ≤ 16 PTYs. Per node:
  ≤ 4 connections. Overall: ≤ 8 authenticated connections. Over a cap → channel open failure.
- **SEC-RA-27 (input caps in vr-ide's handler) — blocker.** Channel window ≤ 2 MiB, bounded queues, no
  allocation from peer lengths. Proptest of handler input → memory bounded.

### Lifecycle
- **SEC-RA-16 (no survivors) — blocker.**
  - Each session's children run in their own process group, and the share runtime tracks every group.
  - Share-off, quit, or a SEC-RA-19/40 end: SIGHUP → SIGTERM → 5 s → SIGKILL.
  - Children are spawned from one long-lived spawner thread with `PR_SET_PDEATHSIG(SIGKILL)` in
    `pre_exec`. Never from tokio blocking-pool threads: PDEATHSIG fires when the spawning *thread*
    exits.
  - vr-ide sets `PR_SET_CHILD_SUBREAPER`.
  - On a crash: the kernel closes the listener, PTY masters close (SIGHUP), pipes close (the helper sees
    EOF and runs its SEC-R20 grace).
  Verify: `kill -9` vr-ide on A with a terminal and a helper live → no listener at once, no session
  process after 60 s + 10 s. Share-off → all gone within 6 s. Exiting a tokio worker leaves its children
  running.
- **SEC-RA-17 (one owner, generations) — blocker.**
  - `flock` on `<state>/share/lock` decides one sharing process per machine; the kernel releases it on
    a crash.
  - One owner task holds `Off | Starting(gen) | On(gen) | Stopping(gen)`. Stale-generation results close
    their sockets, and an accept after `Stopping` is closed before whois.
  - Stop closes the listeners first.
  - No `SO_REUSEPORT`.
  Verify: 100 randomized toggles → the final state matches `ss`. Two processes → one listener. A second
  `SO_REUSEPORT` bind fails.
- **SEC-RA-18 (visible state) — non-blocker.** The status segment is drawn from the owner state:
  "Shared on tailnet · N connected", "paused", or "failed: <fixed reason>".
- **SEC-RA-20 (port in use) — non-blocker.** `EADDRINUSE` → notice naming the port, state `Off`, no
  fallback port. Ports 1024–65535 only.

### B's side: target identity and connect options
- **SEC-RA-21 (B checks the target and auto-pins its host key) — blocker.**
  - Before every connect and every sync, B runs `same_login` on whois of the destination IP. Failure →
    the target is not offered and not connected.
  - B uses vr-ide's own known_hosts with `HostKeyAlias=vr-share-<node id>` and
    `StrictHostKeyChecking=accept-new`: the first key is stored without a prompt (D165, decided by
    code), and a changed key is a hard failure. The notice says "this machine's identity changed" and
    offers "forget this machine's identity", which deletes that one pin.
  - The pin is per node ID, so it survives IP changes.
  Verify: a test server with another host key on the same node → connect fails, no helper upload, no
  sync. Target whois of another user → no spawn of `ssh`.
- **SEC-RA-30 (B's connect argv; reviewed exception to SEC-R25) — blocker.** The `tailnet:` endpoint adds
  exactly these words:
  ```
  -F none
  -o IdentitiesOnly=yes -o IdentityFile=<state>/share/id_ed25519 -o IdentityAgent=none
  -o UserKnownHostsFile=<state>/share/known_hosts -o GlobalKnownHostsFile=/dev/null
  -o StrictHostKeyChecking=accept-new -o HostKeyAlias=vr-share-<node id>
  -o ForwardAgent=no -o ForwardX11=no -o ClearAllForwardings=yes
  -o PasswordAuthentication=no -o KbdInteractiveAuthentication=no
  -p <port> <A's login>@<tailnet IP>
  ```
  `forbidden_word` gets a narrow exception for these exact values on RA endpoints only. Plain `/ssh` and
  host-list SSH workspaces are unchanged.
  Verify: argv snapshots. `StrictHostKeyChecking=no` and any other `UserKnownHostsFile` value are still
  rejected everywhere. `Host * ForwardAgent yes` in a temp HOME's config → no `auth-agent-req` reaches the
  server.
- **SEC-RA-26 (probe only same-login peers) — non-blocker.** Probes go only to peers passing
  `same_login` and online, ≤ 8 at a time, 2 s timeout, ≤ 1 per peer per 60 s. Banners are read (≤ 256 B)
  and compared, never displayed.
- **SEC-RA-28 (key files) — blocker.**
  - `<state>/share/` is created 0700 with the SEC-R1 checks.
  - `host_ed25519` (A) and `id_ed25519` (B, transport only) use `O_CREAT|O_EXCL|O_NOFOLLOW`, mode 0600,
    from `OsRng`. When two processes race, the loser reads the winner's file.
  - A wrong mode, owner or a symlink → refuse with a notice.
  - Keys are never logged or synced, never under `~/.ssh` (AC-RA8), and kept in zeroizing types.
  - A has no authorized list (D165), and a test asserts that no such file is read or written.

### Exposure of the shell (the D125 question)
- **SEC-RA-31 (disclosure and visibility) — blocker.**
  - Share-on (the first time, and in the panel) states in fixed en/vi text: "Any device signed in to
    Tailscale with your account gets a full shell as you on this machine, including your files, SSH keys
    and AI sign-ins."
  - Every new connection shows a notice with the whois host name (sanitized) and node ID suffix.
  - "Disconnect all" exists.
  Verify: snapshots in en/vi. One notice per new connection.
- **SEC-RA-32 (no D125 limits inside the shell; vr-ide's own code stays out of the stores) — blocker.**
  D125 cannot be enforced inside a same-uid shell. A restricted shell would also break AC-RA9 (helper,
  terminals, `remote_ai`). So the remote session gets **no** D125-style limits in the shell. Required:
  (a) no share, discovery, sync or connect code on either machine opens `<state>/accounts`,
  `<state>/ai-login`, `~/.claude` or `~/.codex`. SEC-R19 and SEC-R8 are unchanged: the remote window's
  account switching stays refused, and agents on A use A's own sign-in;
  (b) tests and QC use a throwaway HOME (D125 as written).
  Verify: fs-read spy over discover → connect → sync → disconnect on both sides → no access under those
  folders.

### Settings sync
- **SEC-RA-33 (inert allowlist, validated on receipt) — blocker.**
  - A compile-time allowlist with typed schemas. The receiver validates each item with the same
    validators as a local edit.
  - Proposed allowlist: `tab_width`, `insert_spaces`, `theme` (`[a-z0-9_-]{1,64}`, must exist on the
    receiver), `show_hidden`, `show_ignored`, `scrollback` (bounded), `terminal_*` layout,
    `git_inline_blame`, `ai_width_percent`, `font_family` (≤ 128 printable), `font_size`,
    `line_height`, `language`, and keybindings to command ids that exist on the receiver.
  - Recent workspaces: absolute paths without control characters, marked "from <machine>", never
    auto-opened or restored.
  - SSH hosts: host, user and port only. Entries with `-o`, `-F`, `-i`, `-J`, `-S`, `-E` or `-I` words
    are not synced.
  - Never synced (explicit test list): `ai_tools`, `ai_*` behavior flags, `ai_auto_switch_prompt`,
    `remote.*` (incl. `share_on`, `share_port`, `install_dir`, `helper_download`), `team.*`,
    `cleanup.*`, `plugin_*`, `disk_floor_gb`, `max_highlight_bytes`, `terminal_pass_nul`,
    `languages.toml`, `tailnet:` entries, `<state>/share/*`.
  - Unknown keys are dropped. A payload over 256 KiB or 2 000 items is refused whole.
  Verify: a payload with each never-synced key, `ai_tools` command, host `-o ProxyCommand=x`, theme
  `../../x`, unknown keybinding → nothing applied (hash of the receiver's file for those keys unchanged).
  Property test: every schema key outside the allowlist is ignored.
- **SEC-RA-34 (sync channel) — blocker.**
  - Sync runs only inside a share connection that passed SEC-RA-6/10 (receiver = A side) and SEC-RA-21
    (sender = B side, pinned host key).
  - The handler is in-process, under the reserved SSH user `vr-sync`, with no exec and no PTY.
  - No second listener.
  - Applying items is done by code (USER-13).
  Verify: `vr-sync` exec/pty → refused. `ss` shows one listener per address.
- **SEC-RA-35 (payload from the allowlist, never by subtraction) — blocker.** The sender serializes the
  allowlist struct, not settings.toml text.
  Verify (AC-RA6): canaries in every never-synced setting, in the accounts folder (temp HOME) and in
  env → none in the captured payload.
- **SEC-RA-36 (no values in sync logs) — non-blocker.** The conflict log holds key, timestamps, winner
  and node ID suffix. File 0600, ≤ 1 MiB.
- **SEC-RA-37 (LWW with bounded clocks) — non-blocker.**
  - Each item carries a hybrid logical clock (wall ms + counter + node id).
  - A received clock more than 5 min ahead is clamped to now + 5 min.
  - Items are applied only when newer, so replays are no-ops.
  - Sends are debounced 2 s, with no echo back to the sender.
  - Writes are atomic (temp + rename) and keep sections that are not synced byte for byte.
  Verify: peer clock + 1 year → a local edit wins after 5 min. A replay → no write. One change → one
  write per side.

### DoS, audit, blocking, B5
- **SEC-RA-38 (bounded work) — non-blocker.** Status ≤ 1 per 30 s. Whois ≤ 2 per connection plus the
  60 s re-check. Sync ≤ 1 per 2 s per peer, ≤ 256 KiB. All share work runs off the UI thread with
  bounded queues. 10 000 connects from one fake peer keep UI frame time within budget.
- **SEC-RA-39 (connection audit) — non-blocker.** `<state>/share/log` (0600, 1 MiB, one rotation) records:
  listen/stop, gate refusals (reason kind, node ID suffix), accepted connections (node ID suffix, host
  name, key fingerprint), session end, and sync counts. Never values, commands, PTY bytes or keys.
  Verify: canary flow at trace level → no canary in the log.
- **SEC-RA-40 (local block list: proposed, needs a user decision) — non-blocker.** D165 forbids an
  allow list. A *deny* list of node IDs on A ("Block this machine" from the connection notice or the
  panel) needs no first-time step. It ends that node's sessions at once and refuses it at the gate.
  It is the only way to cut off one machine without tailnet admin access. If the user rejects it,
  SEC-RA-19 (removal from the tailnet) is the only revocation.
- **SEC-RA-41 (B5) — blocker.** With sharing never on and the panel never opened, vr-ide runs no
  `tailscale` and no LocalAPI call, sends no probe, opens no socket and creates no `<state>/share`. Sync
  runs only on machines where sharing or the RA panel was used.
  Verify: spawn/connect spy plus `ss` over a start-to-quit run.

## Coverage by component
| Component | SEC-RA (blockers in bold) |
|-----------|---------------------------|
| listener | **1**, **2**, **3**, **4**, 20 |
| access decision | **5**, **6**, 7, **10**, **19**, **25**, 40 |
| SSH server wrapper | **8**, **9**, **11**, **12**, **13**, **14**, 15, **27** |
| lifecycle / owner | **16**, **17**, 18 |
| B side | **21**, **30**, 26, **28** |
| exposure / D125 | **31**, **32** |
| sync | **33**, **34**, **35**, 36, 37 |
| ops | 38, 39, **41** |

(Numbers 22–24 and 29 were pairing requirements, withdrawn by D164/D165.)

## How the SSH layer authenticates when any key is trusted
- **Client → A**: the authorization is the whois gate on the TCP connection (SEC-RA-6). It runs before
  the banner on the kernel peer address, through the root-owned tailscaled socket (SEC-RA-25), and is
  repeated at auth and every 60 s (SEC-RA-10/19). SSH publickey auth with any ed25519 key adds only
  proof that the client holds *a* key for this session (signature over the session ID) and a
  fingerprint for the log. It must not be treated as identity anywhere in code.
  - **Why the binding holds**: the TCP connection is pinned to the WireGuard peer that sent it. The
    source IP on `tailscale0` is authenticated per node. Off-tailnet spoofing (TA2) cannot complete a
    TCP handshake because the SYN-ACK is routed through `tailscale0`, and SEC-RA-1/3 drop such sockets
    where `SO_BINDTODEVICE` is available.
  - **Hence the hard rules**: whois is per accepted socket, never cached by IP across connections or
    taken from SSH data, and A's own addresses are refused.
- **A → client (server authentication)**: Tailscale authenticates A's node IP on B, but not which
  process on A listens. So B verifies `same_login` for the target (SEC-RA-21) and pins A's host key per
  node on first use (`accept-new`, no prompt). This defends every connection after the first against a
  squatter on A. A squatter present at the very first connection wins until the user forgets the pin
  (residual R-6).
- **Not done**: accepting the `none` method. It would work technically, but it changes OpenSSH client
  behavior, removes the audit fingerprint, and makes a future return to key-based auth harder.

## SSH server library choice
| Option | Maturity / posture | Verdict |
|--------|--------------------|---------|
| **`russh`** (successor of thrussh, maintained by the Warpgate authors; tokio, already in `Cargo.lock`) | Maintained, pure Rust protocol code, a server `Handler` trait with one method per channel/global request (SEC-RA-12 can be enforced method by method), and access to the session ID and per-connection handler state (needed for SEC-RA-6/10). Crypto backend `ring` or `aws-lc-rs` (the latter needs a C/cmake toolchain). In production in Warpgate (an SSH bastion). Terrapin (CVE-2023-48795) fixed with strict KEX in 0.40.2. I know of no independent audit. The current RustSec/GHSA list for it is unverified by me and must be checked before pinning. | **Recommended.** Pin the exact version, use the `ring` backend, turn off unused features, restrict algorithms (SEC-RA-8), wrap it in a `vr-share` crate with a deny-by-default handler, and add `cargo deny` advisories to CI. |
| `thrussh` | Unmaintained, pre-Terrapin. | Reject. |
| libssh (C) via FFI | Mature, but C in-process, a native build dependency, and server mode had a full auth bypass (CVE-2018-10933). | Reject. |
| `ssh2` (libssh2) | Client only. | Not applicable. |
| System `sshd -D -f <own config>` as the user | Most battle-tested. But it is often not installed on desktops, it is a separate process, and it cannot express "authorize by whois" without an `AuthorizedKeysCommand` helper. | Fallback only if russh blocks AC-RA9. |
| Tailscale SSH (`tailscale set --ssh` + ACL `ssh` rules) | Identity-native and matches D164/D165 exactly (it authorizes by Tailscale identity). But it changes tailscaled config and the tailnet policy, may need operator rights, and runs sessions under tailscaled (root). | Reject for USER-4/D163. Note that it is the product that already does what D165 asks; if the user ever relaxes USER-4 for Tailscale settings, it removes the embedded server entirely. |

## Residual risks under D164/D165 (accepted unless the user changes the rule)
- **R-1 compromised device on the same login.** Malware on any of the user's nodes (old laptop, family
  PC, a server, a phone's SSH app) gets a shell on every sharing machine with no key and no prompt,
  including AI tokens and `~/.ssh` (RA-A1). One compromise becomes all machines. Lowered only by
  visibility (SEC-RA-31/39), the optional block list (SEC-RA-40) and removing old nodes in the Tailscale
  admin console.
- **R-2 other Unix users on a same-login node.** Whois identifies the node, not the local user. On a
  multi-user B (shared desktop, a server), any local account gets A's shell as the user. With D165
  there is no control for this. The pre-D165 per-machine key on B was what stopped it.
- **R-3 stolen Tailscale identity or session.**
  - Phishing, or a stolen session cookie, of the Google/GitHub account → `tailscale up` on the
    attacker's machine → a new same-login node → a shell.
  - A copied node state file (root-only) → node impersonation until the node key expires.
  - Mitigations outside vr-ide: MFA on the identity provider, Tailscale device approval, Tailnet Lock,
    node key expiry. vr-ide could refuse nodes created in the last N minutes or require a node key
    signature under Tailnet Lock (uncertain availability in whois). Not proposed as blockers.
- **R-4 CI, containers and auth keys.** Nodes joined with an untagged auth key the user created are
  owned by the user's login and pass `same_login`. Any job or container holding that auth key gets A's
  shell. Advice: tag auth keys. vr-ide cannot tell these nodes apart reliably; an `Ephemeral` flag may be
  visible in whois (uncertain).
- **R-5 whois spoof through local socket access.**
  - Only root (or tailscaled itself) can serve the root-owned socket checked by SEC-RA-25, so a non-root
    local attacker cannot spoof whois.
  - A same-uid attacker on A already owns A.
  - Root on A is out of scope.
  - Residual: systems where tailscaled is rootless/userspace are refused, not protected.
- **R-6 first-use squatter on A.** A squatter that holds the port at B's very first connection is pinned
  by `accept-new`. It receives that session (typed secrets, saved code, synced inert settings) until the
  user forgets the pin. It needs another local user on A who wins a port race.
- **R-7 tailnet admin / control plane** (TA7) can make any node "same login" → a shell. Previously
  bounded by keys, now not.
- **R-8 AI agents on any same-login node** (TA4) can open a shell on A without reading any file. Treat
  any agent with network and shell access on one machine as having access to all sharing machines.
- **R-9** Same-uid programs on A, double-forked survivors after a crash, and off-tailnet packets reaching
  the accept loop where `SO_BINDTODEVICE` is refused (dropped before the banner) are accepted as in the
  remote model. Linux only; macOS and Windows are not covered.

## Recommended spec changes
1. **AC-RA3 is stale.** It still says "an unpaired key … is refused; a paired key … connects". Rewrite
   it as: "a password attempt, a connection from another login, a tagged node, a shared-in node, an
   expired node, A's own address, or any connection when whois is unavailable is refused before the
   banner; any key from a same-login node connects".
2. **Item 3:** add that whois runs per accepted socket on the kernel peer address. Lookups go through
   the root-owned tailscaled socket only, never the CLI or `TS_SOCKET` (SEC-RA-25). Unknown or failed
   whois answers refuse (fail closed). A re-check every 60 s ends sessions of removed, expired or
   re-tagged nodes (SEC-RA-6/10/19). A's own addresses are refused (otherwise any local user on A
   gets in).
3. **Item 3, user decision needed:** state the residual risks R-1..R-4 and R-8 in the spec and in the
   share-on text (SEC-RA-31). Offer two options:
   - (a) the **deny-only block list** (SEC-RA-40), compatible with D165;
   - (b) an **automatic per-node key pin on A**: the first key from a node is stored by code with no
     prompt and required afterwards. It closes R-2 and part of R-3 at no user cost, but it is a
     stored key list, which D165 removed.
   Recommend (a) now and asking the user about (b).
4. **Item 4:** B checks `same_login` for the target and auto-pins A's host key per node
   (`accept-new`, vr-ide's own known_hosts, `HostKeyAlias=vr-share-<node>`). A changed key is a hard
   failure with a "forget this machine's identity" action. The connect argv needs a reviewed
   exception to SEC-R25 `FORBIDDEN` (SEC-RA-21/30); record it as a decision.
5. **AC-RA1 / item 2:** bind only to addresses on tailscaled's tun interface, with `SO_BINDTODEVICE`
   where allowed. Re-check on change. Refuse userspace/rootless tailscaled and CGNAT look-alikes. The
   loopback bind exists in test builds only (SEC-RA-1..4).
6. **AC-RA2:** reword as "no listener at once; no share-session process after the 60 s helper grace +
   10 s" (SEC-RA-16).
7. **Item 7 / AC-RA9:** list what the server supports (login-shell `-c` exec, separate stdio,
   EOF/exit-status, multiple sessions, `-N` masters, PTY shell, keepalive) and what it refuses (all
   forwarding, agent, X11, subsystems incl. sftp, env beyond `LANG`/`LC_*`/`TERM`) (SEC-RA-12/14).
8. **Item 5 (sync):** an explicit inert allowlist instead of "settings.toml user section". Name the
   never-synced settings that run programs or widen rights. SSH hosts sync with host/user/port only.
   Sync runs as an in-process handler on the share connection. HLC clocks with a skew clamp. Peer recent
   workspaces are never auto-opened (SEC-RA-33..37). Under D165 the sender set is "every same-login
   node", so this allowlist is the only barrier against spreading code execution.
9. **Constraints:** refuse sharing as root (SEC-RA-11). One sharing process per machine (SEC-RA-17). Port
   in use → notice, no fallback (SEC-RA-20). Minimum Tailscale version with non-root whois (SEC-RA-25).
   B5: no Tailscale call until the panel opens (SEC-RA-41).
10. **D125:** no shell-level limits (they cannot be enforced for the same uid and would break AC-RA9);
    vr-ide's own RA code never touches account stores (SEC-RA-32). Disclose this at share-on.
11. **Default port 2222** collides with common Docker/dev SSH containers. Consider a rarer default
    (usability, not security).
