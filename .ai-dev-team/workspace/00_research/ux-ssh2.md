# ux-ssh2: how other tools present saved SSH connections (research lens for REQ-SSH2)

Method: 6 web searches (no page bodies fetched in full). Items marked [src] come from a cited page or search
snippet; items marked [known] are general product knowledge NOT verified this session (treat as hypotheses).
Blocked sites: none blocked. Not found: VS Code Remote Explorer status UI docs, FileZilla Site Manager field list,
WinSCP unknown-host-key dialog wording.

## 1. Connection list
- PhpStorm: servers live in Settings > Build, Execution, Deployment > Deployment; the "Remote Host" tool window
  (Tools > Deployment > Browse Remote Host) shows one server picked from a dropdown, tree below. Server configs
  are stored per project in .idea and can go to VCS [src 1][src 5]. After IDE restart the tool window can show the
  host as "disconnected" [src 6]. Lesson: one picked server at a time is the thing vr-ide improves on (tree per
  connection beside local).
- WinSCP: Login dialog with a "stored sites" tree; Edit loads the site into the form; Save asks a name and has a
  "Save password" checkbox [src 2]. Dialog shows at startup / when last session closes (configurable).
- Zed: remote projects modal lists saved SSH hosts and recent remote projects; editing the list verifies the
  connection works before writing to settings [src 3]. Nicknames show instead of raw host in recents [src 3].
- VS Code Remote Explorer: SSH targets list from ssh config, "+" to add, context actions connect / new window [known].
  vr-ide deliberately differs (only IDE-saved entries).
- FileZilla Site Manager [known]: list of sites left, form right, "Connect" and "OK" buttons.

## 2. Add / edit form
Expected in every tool [src 1][src 2][known]: Name (label), Host, Port (default 22), User, Auth method
(password | key file), Password or key path + passphrase, "Save password" choice, initial/root path.
- PhpStorm adds: Test Connection (enabled once credentials entered), Root path with "Autodetect" (from user's
  home), choose/create an SSH config, "Save password" checkbox [src 1]; plus Mappings, Excluded paths, FTP vs SFTP
  type, web server URL (extras).
- WinSCP adds: protocol, advanced tabs (proxy, tunnel, env, shell), master password (extras) [src 2].
- Zed validates on save [src 3].
Simple vr-ide form: Name, Host, Port, User, Auth (password / key file), Secret (password or passphrase), Start
folder (default: remote home), [Test connection]. Given the decision "passwords ARE saved", the per-connection
"Save password" checkbox is not needed; just show that the secret is stored in the OS keyring.

## 3. Connect states and how a tree shows them
Sources are thin here; mostly [known] patterns.
- Connecting: spinner on the connection root row, row stays expandable; children load lazily (PhpStorm panel
  shows a progress line) [known].
- Auth failed: do not loop; show an inline error on the root row plus an "Edit connection" action. WinSCP asks
  for the password again only when the saved/blank one fails [src 2]. Do not re-prompt silently.
- Host key unknown (first connect): modal showing key type + fingerprint (SHA256) with Accept and remember /
  Cancel (OpenSSH, WinSCP, PhpStorm all do this) [known; WinSCP can import verified host keys from other tools
  so users avoid re-verifying, src 2].
- Host key changed: hard stop, red warning, NO one-click accept; explain possible attack; offer "Replace key"
  only behind a second explicit step. VS Code just errors "host key verification failed" and users fix
  known_hosts by hand [src 4], a common complaint.
- Offline / unreachable: root row greyed with a short reason (timeout, refused, DNS) and a Retry action.
- Reconnecting: Zed auto-retries up to 3 times, keeps the remote daemon alive while it retries, and backs up
  unsaved changes locally [src 3]. Show "Reconnecting (2/3)" on the root row; after the last try fall to Offline.
- Version-mismatch class of errors does not apply (no remote server binary in vr-ide's plan).

## 4. Remote trees beside local
- PhpStorm: separate tool window, not mixed with the project tree [src 5][known].
- Zed/VS Code: a window is either local or remote, so no mix [known]. WinSCP commander shows two panes.
- vr-ide's choice (sibling root per connection in the explorer) is closest to Nautilus "Other Locations"
  mounts and the Files sidebar [known]. Needs a clear remote badge/icon + "user@host" subtitle on the root and
  a path breadcrumb so a remote file is never mistaken for a local one; editor tab title for remote files should
  carry the connection name.

## 5. Terminal placement and per-host terminals
- VS Code Remote-SSH opens integrated terminals in the remote window by default [known]. Zed opens terminals on
  the remote host in remote projects [known]. PhpStorm: Tools > Start SSH Session opens a terminal tab titled
  with the host [known].
- Consensus: tab title = connection name; "new terminal" for the same host is just another tab; closing the tab
  ends only that shell, not the connection (matches the REQ). Starting directory: connection's start folder.
- Zed keeps the session alive in the background so reconnect is cheap [src 3] (parallel to "closing a tab keeps
  the connection").

## 6. Saved passwords
- WinSCP: saved password is used automatically for every auth in the session; if blank, asks when other methods
  fail; warns "not recommended unless protected by a master password"; admins can disable storing [src 2].
- PhpStorm: "Save password" checkbox; stored via IDE credential store (keyring) [src 1][src 5].
- Known failure: PhpStorm forgets saved SFTP passwords for some sites after restart (IJPL-163612) [src 5], and
  repeated credential prompts with ssh-agent on Windows [src 5].
- Implication for vr-ide: since saving is mandatory, handle "keyring unavailable/locked" explicitly (headless
  Linux, no Secret Service): show a clear error, never silently fall back to plaintext or to re-asking forever.

## 7. Empty state
[known] Typical: a short line "No connections yet" + a single "Add connection" button inside the explorer
section. WinSCP opens straight on a new-site form when the list is empty [known]. Recommend: section header
with "+", and body text + button when empty; no wizard.

## Expected (must have)
1. Name, Host, Port=22, User, auth = password or key file (+ passphrase), start folder, Test connection.
2. Secret saved in OS secret store, used silently on reopen; editing lets the user replace/clear it.
3. Host key flow: unknown = fingerprint prompt (remember on accept); changed = blocking warning, no easy accept.
4. Per-connection tree root with states: connecting, connected, auth failed, offline, reconnecting; error text
   on the row, Retry and Edit actions; never an endless prompt loop.
5. Auto-reconnect with a small bounded retry count, then Offline; open remote files marked / protected, unsaved
   edits not lost (Zed backs them up locally [src 3]).
6. Lazy directory listing, loading indicator, errors per folder (permission denied) not per connection.
7. Remote root visually distinct (icon, user@host) beside local folders; remote tabs show connection name.
8. Terminal tab: title = connection name, one per connection plus "new terminal", closing keeps connection,
   disconnect closes its tabs (per REQ).
9. Empty state with one Add button; context menu on root: Connect/Disconnect, New terminal, Edit, Remove.
10. Remove connection also deletes its stored secret.

## Nice extras (skip for simple)
Jump host / ProxyJump, port forwarding, agent forwarding, ssh-agent / Pageant auth, proxy settings, mappings and
excluded paths, upload-on-save deployment, sync/compare, two-pane commander, folders/groups of sites, import from
~/.ssh/config or FileZilla/WinSCP (WinSCP does import [src 2]; REQ forbids ssh config), master password, colour
tags per host, connection keep-alive tuning, per-site encoding / shell / env.

## Pitfalls users complain about
- Saved password forgotten after restart, or asked on every open [src 5].
- Host key changed gives only a cryptic "verification failed"; user must edit known_hosts by hand [src 4].
- Reconnect loops / stuck in "retry" with no way out or no visible reason [src 4][src 3 fixed hang/panic on slow
  reconnect].
- Tool window shows "disconnected" after restart with no hint how to reconnect [src 6].
- Opening a remote project while it is still reconnecting makes the connect fail (Zed 0.134.4 fix) [src 3].
- Silent fallback: key auth fails, then password prompt appears with no explanation of which method failed.
- Password stored in plaintext config when the keyring is missing.
- Remote and local files look identical, so users edit or delete the wrong one.
- Slow big directory listings freezing the UI; no cancel.

## Sources
1. https://www.jetbrains.com/help/phpstorm/deployment-connection-tab.html
2. https://winscp.net/eng/docs/ui_login_save , https://winscp.net/eng/docs/ui_login_session ,
   https://winscp.net/eng/docs/security_credentials , https://winscp.net/eng/docs/ui_import
3. https://zed.dev/docs/remote-development , https://zed.dev/blog/remote-development ,
   https://zed.dev/releases/stable/0.134.4 , https://zed.dev/releases/preview/0.157.1
4. https://code.visualstudio.com/docs/remote/troubleshooting , https://docs.icer.msu.edu/Resetting_Known_Hosts
5. https://www.jetbrains.com/help/idea/settings-tools-ssh-configurations.html ,
   https://intellij-support.jetbrains.com/hc/en-us/community/posts/35576141539346/comments/35580272450706 ,
   https://goteleport.com/docs/server-access/guides/jetbrains-sftp
6. https://intellij-support.jetbrains.com/hc/en-us/articles/36404619616914
