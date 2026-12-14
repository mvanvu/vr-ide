# Spec REQ-SSH2 — SSH as an explorer tool

has_ui: yes (terminal UI: explorer section, add/edit form, host-key dialog, terminal tabs)
security_sensitive: yes (stored passwords and key passphrases, askpass, host keys)
status: draft (leader, user away) — design needs the user's approval before any build (D-NOAI-16)
research: 00_research-ssh2.md; decisions: D-SSH2-1 (confirm-on-return)

## Goal
SSH becomes a tool inside the explorer. The user saves SSH connections in the IDE, opens one from the explorer, browses
the server's files in a tree beside the local folders, and gets an SSH terminal tab placed like a file tab. There is no
command, slash command, palette entry or key for SSH any more. Reopening a saved connection never asks for its password.

## User request (REQ-SSH2 parts)
1. SSH is a tool inside the explorer. 2. No command at all for SSH (slash, palette, keys). 3. Explorer UI opens SSH
connections, like PhpStorm's Remote Host but in the IDE's own UI and simpler. 4. Files and folders come from the server.
5. Opening a connection also opens an SSH terminal tab, fullscreen like today's terminal, placed like a new file tab.
Settled with the user (07:51–07:53): list = IDE-saved connections only, never ~/.ssh/config hosts; add/edit in the
explorer; passwords and key passphrases are saved so reopening never asks (OS secret store); one tree per connection
beside local folders, no whole-window SSH workspace; one terminal tab per connection + "New terminal" for the same host;
closing a tab keeps the connection; disconnect closes its tabs; keep the vr-server helper and protocol.

## Scope
In: explorer "SSH" section; saved-connection store; secret store (keyring + keyutils fallback); add/edit/remove form
with Test connection; connect/disconnect/retry; host-key dialog; terminal tabs in the editor tab strip; session restore of
the list and open state; removal of every SSH/remote command surface, popups, login tabs, recent-host stores, the
`ssh_fullscreen` setting and their i18n/tests/docs.
Out (skip for simple): ProxyJump/forwarding fields, proxy, path mappings, upload-on-save, sync/compare, groups, import
from ~/.ssh/config or other tools, master password, colour tags, keep-alive tuning, per-host shell/env, two-pane browser.

## Acceptance criteria
- AC-1 Given no saved connection, When the explorer shows, Then an "SSH" section shows one line and an "Add connection"
  action; there is no SSH entry in slash commands, the palette or the keymap (grep and command-table test).
- AC-2 Given the add form, When the user fills Name, Host, Port (default 22), User, Auth (Default/agent | Password |
  Key file + passphrase), the secret and an optional Start folder and saves, Then the connection appears as a root row
  `name  user@host` and survives a restart; the store file is 0600 and holds no secret.
- AC-3 Given a saved connection with a password, When the user opens it after a restart, Then it connects without any
  prompt; the secret is read from the Secret Service (or, without one, from the login-session keyring after one ask
  per login session) and never appears in argv, environment, logs, snapshots or the store file.
- AC-4 Given an unknown host key, When the user runs Test connection or the first connect, Then a dialog shows host and
  SHA256 fingerprint with Accept/Cancel; Accept remembers it in known_hosts through ssh; Cancel aborts with no change.
- AC-5 Given a changed host key, When connecting, Then the row shows a blocking "host key changed" error with the
  `ssh-keygen -R` hint and no accept action.
- AC-6 Given a wrong stored password, When connecting, Then ssh is given exactly one attempt, the row shows "auth failed"
  with Retry and Edit, and nothing loops.
- AC-7 Given a connected root, When the user expands folders, Then files and folders come from the server lazily, with
  per-folder errors and a loading row; a remote file tab title carries the connection name.
- AC-8 Given a connection is opened, Then one SSH terminal tab opens in the editor tab strip, fullscreen like today's
  terminal, titled with the connection name; "New terminal" on the row adds another tab for the same host.
- AC-9 Given SSH terminal tabs, When the user closes a tab, Then the connection stays; When the user disconnects, Then
  all its tabs close, then the helper ends, then the master ends (no process left).
- AC-10 Given a drop, Then the row shows reconnecting (n/3) then offline with Retry, and open tabs show "connection lost".
- AC-11 Given Edit changes host or user, Then the stored secret is deleted; Given Remove, Then the store entry, its
  secret and today's Forget clean-up (helper, recovery copies) go.
- AC-12 Given a restart with connections open before, Then they show disconnected with expanded folders remembered and
  connect only on click; SSH terminal tabs are not replayed.
- AC-13 Local vs remote safety: every command still routes to the right side (remote_guard / place_audit re-pointed to a
  live connection + an SSH tab, green).
- AC-14 USER-22 for the removed SSH commands: a repo grep for the removed command names, keys, setting and i18n keys
  lists zero hits.

## Edge cases
No Secret Service running; keyring locked (timeout, then ask once); helper install on a new server (tab shows
"starting"); server without the helper's platform (tree and tab show the error, no fallback transport); user's own
ControlPath in ~/.ssh/config (vr-ide forces its own); duplicate names; editing a connection while it is connected
(apply on next connect); remove while connected (disconnect first); max open connections (MAX_SESSIONS).

## Constraints
System OpenSSH + SSH_ASKPASS re-exec of the vr-ide binary (SSH_ASKPASS_REQUIRE=force, NumberOfPasswordPrompts=1);
no russh/libssh2/tokio. Secret never in a file, argv, env, log or snapshot. ~/.ssh/config still applies to a saved host.
vr-server and vr-proto unchanged. Keys follow USER-5 (no new key needed: no SSH key at all). Build after LT-CLOSE,
LT-ROOT and RM-VRIDE merge. One build + full test run per batch (CLAUDE.md).

## Open questions
Answered with the Recommended option while the user is away (D-SSH2-1, confirm-on-return): Q1 restored connections
disconnected until clicked; Q2 no Secret Service → login-session keyring; Q3 ~/.ssh/config applies.
