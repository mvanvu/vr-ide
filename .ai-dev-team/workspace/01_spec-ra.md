# Spec RA — Remote access between the user's own machines (Tailscale)

Status: draft for user review. Decisions: D163.

## Goal
From vr-ide on machine A the user turns on "Share this machine". From vr-ide on machine B (same Tailscale account) the user sees A in a list and opens it as an SSH workspace (the SSH-as-workspace feature of phase 4). Closing vr-ide on A ends the share. The user's settings follow them between their own machines.

## Scope
1. Tailscale detection and status: vr-ide reads `tailscale status --json` (no sudo). If Tailscale is missing or logged out, the share panel says so and shows the one-time steps (install, `tailscale up`, log in with Google or GitHub). vr-ide never installs or logs in for the user.
2. Share on machine A:
   - `remote.share_on` starts vr-ide's own SSH server (a library server inside vr-ide, not the system sshd), bound only to this machine's Tailscale IPv4/IPv6 address on a fixed port (default 2222, setting `remote.share_port`).
   - It accepts only public keys that the user's other vr-ide machines presented through the pairing below; no passwords; no root.
   - The shell runs as the current user. The server stops when the user turns sharing off or vr-ide exits (normal quit, crash: the process is the server, so it dies with it).
   - A status bar segment shows "Shared on tailnet · N connected".
3. Access rule (user, D164): being logged in with the same Google/GitHub identity is the whole consent. No pairing dialog and no code.
   - Machine B lists peers from `tailscale status --json` that run vr-ide share (probe the port over the tailnet).
   - A accepts a connection only when the connecting node belongs to the same Tailscale login as A (checked by A from Tailscale's own view of the peer, `tailscale whois <peer addr>`, never from anything the peer claims). Nodes of other users, tagged nodes and shared-in nodes are refused.
   - No first-time step and no stored key list (user, D165): every connection is decided only by the same-login check at that moment. A on + B logged in with the same Google/GitHub = connect. The SSH key on B is just transport; A keeps no authorized list.
4. Connect from B: the peer appears in the SSH workspace picker as `tailnet: <host>`; connecting uses the SSH workspace code path with vr-ide's own key (`<state>/share/id_ed25519`, 0600). No change to ~/.ssh.
5. Settings sync (peer to peer over the tailnet, between paired machines of the same user):
   - Synced: settings.toml user section, keybindings, theme, recent workspaces (paths as text), SSH host list without keys or passwords.
   - Never synced: AI accounts, account stores, tokens, keys, passwords, anything under the accounts folder.
   - Last-writer-wins per item with a timestamp; a sync runs when two paired machines see each other online and when a synced setting changes; a conflict log entry is written.
6. i18n en/vi for every new text.

7. Same remote path as SSH-as-workspace (user, 21:4x): connecting to a shared machine runs exactly the same code path and guarantees as the SSH workspace being built now (S10a…S14): the same place model and SSH section, the same remote helper start over SSH, the same explorer/terminal/git/search/AI behaviour and refusals, the same remote_guard sweep. RA adds only the transport (tailnet peer list, pairing, vr-ide's own server and key); it never forks a second remote implementation. The embedded server therefore supports everything that path needs (exec of the helper, the channels and forwarding it uses), proven by running the SSH-workspace test suites and the remote_guard sweep against it.

## Out of scope
Sharing with other people; machines outside the user's tailnet; a cloud settings store; installing Tailscale.

## Acceptance criteria
- AC-RA1: With Tailscale up, Share on starts a server listening only on the Tailscale addresses; nothing listens on other interfaces (checked with the socket list).
- AC-RA2: Closing vr-ide (quit or kill) leaves no listener and no child process.
- AC-RA3: An unpaired key, a password attempt or a peer of another Tailscale user is refused; a paired key of the same user connects.
- AC-RA4: A node of the same Tailscale login connects with no prompt on either machine; a node of another login, a tagged node or a shared-in node is refused before any channel opens; the login is read from `tailscale whois` on A, not from the peer.
- AC-RA5: B opens A as an SSH workspace from the picker and works as with any SSH host; disconnect and share-off end it.
- AC-RA6: Settings change on A appears on B after both are online; AI accounts and credentials never leave the machine (test asserts the sync payload).
- AC-RA7: Without Tailscale the panel explains the steps and nothing listens.
- AC-RA8: No sudo, no system service, no ~/.ssh change (USER-4).
- AC-RA9: The SSH-workspace suites (remote_connect*, remote_explorer, remote_file, remote_git, remote_search, remote_terminal, remote_ai, remote_lifecycle) and `--test remote_guard` pass when the server end is vr-ide's own embedded server instead of a system sshd; RA starts after S13a on team/ssh-ws so it builds on the finished path.

## Constraints
USER-13 (code decides pairing filters, sync merge, start/stop), D125 (never read account stores), USER-4, B5 (users who never turn sharing on see no change).

## Open questions for the user
None blocking; the user may change D163 defaults (port, peer sync) at review.

## Rev 2 (leader, from 02_threat-model-ra.md; these lines override the text above where they differ)
- AC-RA3 (rewritten): a connection is refused unless tailscaled (root socket, SO_PEERCRED uid 0, TS_SOCKET ignored) reports for that exact socket peer address a node of the same numeric UserID, untagged, not shared-in, not expired; whois runs per socket before the banner and again at auth (same node) and every 60 s; A own addresses and loopback are refused; publickey of any key is accepted only after that check and only after signature verification; method none is never accepted.
- Item 3 addition (D167): a block list on A (block a node or login, revoke now) is allowed; it only blocks and stores no allow list, so D165 holds.
- Item 4: B checks the target with whois too and pins A host key per node with accept-new and no prompt; a changed host key stops the connection; this needs a recorded exception to SEC-R25 for vr-ide own key path (D167).
- AC-RA1: bind only the tailscaled tun addresses (SO_BINDTODEVICE when allowed); refuse rootless or userspace-networking tailscaled; port in use = say so, never switch port.
- AC-RA2: no listener right after stop or exit; no session process after a 60 s + 10 s grace (subreaper, spawn from a long-lived thread).
- Item 5: the synced set is an explicit allowlist (02_threat-model-ra.md SEC-RA-33/35: payload built from the allowlist, never by subtraction; never ai_*, remote.*, team.*, cleanup.*, plugin_*, lsp, tokens, keys); sync runs in-process over the share connection; hybrid logical clock with clamped skew.
- Item 7: the server supports exec via the user login shell -c, split stdout/stderr, stdin EOF, exit-status/signal, several sessions per connection, -N connections, PTY with a login shell, keepalive; it refuses every tcpip/streamlocal/x11/agent forwarding, every subsystem including sftp, and env other than LANG/LC_*/TERM.
- Constraints: no share when vr-ide runs as root; one share process per machine (flock); minimum Tailscale version; B5: no Tailscale call until the share panel opens.
- D125: a shell on A runs as the same user and can read anything that user can, including AI tokens; RA code itself never touches account stores, and turning share on says this in one line (residual R-1, R-8).
- Default port 47622 (2222 collides with common containers).
- Library: russh pinned with the ring backend and cargo-deny, after an advisory check at the start of the build row.
