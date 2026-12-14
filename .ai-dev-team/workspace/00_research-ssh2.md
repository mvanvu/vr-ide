# REQ-SSH2 research synthesis (2026-12-13)
Inputs: 00_research/ux-ssh2.md, 00_research/tech-ssh2.md, plus read-only checks of the code they cite. Paths are under
crates/. The user's decisions (see decisions.md 07:50-07:53) are fixed and not reopened here.

## 0. What was verified, and what stays unverified
Verified in the repo this session:
- No askpass, keyring, zeroize, oo7, russh or tokio anywhere (grep of every Cargo.toml and *.rs). All new.
- argv.rs:33-49 `FORBIDDEN` includes `-f`, `StrictHostKeyChecking`, `UserKnownHostsFile`; `login()` argv.rs:101-111 is
  `ControlMaster=auto [ControlPath, ControlPersist=no] -N`. A headless master needs no `-f`: spawn `ssh -N` as a child
  with null stdin and no controlling tty, `ControlPersist=no`, owned by a Connection. The lens's "allow -f" question
  is moot.
- control.rs:131-140: if the user's ssh config sets a `ControlPath`, vr-ide adds no control option and does not own
  the master (no `-O exit`). Conflicts with "disconnect closes": saved connections should always pass vr-ide's own
  socket (`-o` wins over the config file).
- Places are not a whole-window mode: places.rs:1-10 says "the window itself is always LOCAL's", and each SSH place
  already has its own explorer section, folders, watch and git beside the local roots. place_table.rs routes every
  command to a place (`Any`/`Placed`/`LocalOnly`, 13 LocalOnly rows). The tree half of REQ-SSH2 mostly exists already.
- Remote PTY over the helper exists and is used: terminal.rs:1310 `spawn_remote` (place-bound, env allow-list SEC-R19),
  vr-remote/src/pty.rs (credit flow control, ends with ConnectionLost on a drop, D32 no reattach), tests/pty.rs.
- Editor strip is docs only (ui/tabs.rs:1, app.rs:159 `docs: Vec<Document>`). `TermRole` is `Plain | SshMain(PlaceId)`
  (terminal.rs:105). Fullscreen renderer ui/ssh_view.rs draws one vr-ide status row the remote cannot imitate.
- `kept_terminals` (session.rs:1236) already leaves out ssh, remote and login tabs; `MAX_SSH = 8` (session.rs:162),
  `MAX_SESSIONS = 16` (ssh/mod.rs:30); keymap.toml:93 `ctrl+f1 = remote.connect`; settings.toml:39 `ssh_fullscreen`.
- Test rig: vr-remote/tests/bin/fake-ssh (103-line sh) already has a `password` mode; e2e_sshd.rs runs a real
  user-level sshd. tests/remote_guard.rs is the same-path guard sweep over every command in a window with a place.
- Local OpenSSH is 9.6p1, so `SSH_ASKPASS_REQUIRE` (OpenSSH >= 8.4) is available here; a Secret Service
  (org.freedesktop.secrets, gnome-keyring) runs in this user session.
- Migration data on this machine: no `remote-recent` file, no `[[ssh]]`/`[remote]` in session.toml, `ssh-recent` holds 1 line.
- Removal volume: about 13.3k lines in ssh/, remote/, places/place*, commands/ssh.rs, commands/remote.rs (wc), not all
  of which goes (see decision f).
Unverified (from memory or general product knowledge, treat as hypotheses until a spike):
- OpenSSH sends the unknown-host-key confirmation through askpass when no tty (prompt text holds the SHA256
  fingerprint), and a CHANGED key under the default `StrictHostKeyChecking=ask` aborts without any prompt.
- `keyring` v3 crate features (`sync-secret-service`, `linux-native` keyutils), `oo7` file backend behaviour, `zeroize`.
- All UX items marked [known] in ux-ssh2.md (VS Code/Zed/FileZilla behaviour, empty states); they shape but do not bind.

## 1. What users expect
Must have (simple version):
1. Explorer section "SSH" with a "+" in its header; empty state = one line + "Add connection" button, no wizard.
2. Form fields: Name, Host, Port (22), User, Auth (Default/agent | Password | Key file + passphrase), Secret, Start
   folder (default: remote home), [Test connection]. No "save password" checkbox (saving is mandatory); a line says
   the secret is kept in the system keyring. Editing host or user drops the stored secret (bound to id + host + user).
3. Root row per saved connection: icon + name + `user@host`; states connecting / connected / auth failed / host key
   unknown / host key changed / offline / reconnecting (n/3); error text on the row; Retry and Edit actions; never an
   endless prompt loop (one attempt with the stored secret, then stop and say which method failed).
4. Context menu on the root: Connect/Disconnect, New terminal, Edit, Remove (Remove also deletes the secret and offers
   the helper and recovery-copy clean-up today's Forget does, remote/forget.rs).
5. Lazy tree, per-folder errors (permission denied), loading row; remote files never look local (tab title carries
   the connection name, breadcrumb).
6. Host key: unknown = fingerprint dialog, accept remembers; changed = blocking warning, no accept button.
7. Terminal: open = fullscreen tab titled with the connection name, one per connection, "New terminal" adds more;
   closing a tab keeps the connection; Disconnect closes its tabs; a drop shows "connection lost" in the tab.
Skip for simple: ProxyJump/port/agent forwarding fields, proxy, mappings, upload-on-save, sync/compare, groups/folders,
import from ~/.ssh/config or other tools, master password, colour tags, keep-alive tuning, per-host shell/env, a
two-pane browser. (~/.ssh/config still APPLIES to the ssh process for that host: see Q3.)

## 2. Decisions
(a) SSH terminal tab transport
- A1 Helper PTY (`spawn_remote` re-keyed from place to connection). Pros: built and tested (credit flow, SEC-R19
  env allow-list, D32 drop handling); all tabs share the helper channel, so no sshd MaxSessions cap (default 10);
  exact start folder. Cons: the first tab waits for the helper install on a new server; no terminal where the helper
  cannot run. Cost S-M. Risk low.
- A2 `ssh -tt -o ControlMaster=no -o ControlPath=<sock> <target>` in a local PTY. Pros: instant after the master is up,
  works without the helper. Cons: one sshd session per tab (MaxSessions), start folder needs a quoted remote `cd`
  command (injection surface), new fake-ssh PTY mode, second terminal path to secure. Cost M. Risk medium.
- A3 A1 when the helper is live, A2 as fallback. Pros: best coverage. Cons: two paths, double tests. Cost L. Risk medium.
- **Recommended: A1**: one tested transport, and the helper is mandatory for the explorer anyway; show "starting" in
  the tab while it installs.

(b) Host-key handling
- B1 In-IDE dialog through askpass: the askpass child relays the confirmation prompt over a 0600 socket in the 0700
  socket dir; the IDE shows host + fingerprint (from the prompt, sanitized) with Accept/Cancel; askpass prints `yes`
  only after Accept. A changed key is detected from ssh's exit/stderr and shown as a blocking error with the
  `ssh-keygen -R` hint, no accept. Pros: one flow for every connect, works headless, fits saved passwords. Cons: prompt
  parsing is text-based (unverified wording); socket protocol is new security code. Cost M. Risk medium.
- B2 One-time visible login tab for the first connect (today's flow). Pros: little new code. Cons: the user types the
  password again in a terminal although the form stored it; the typed secret can sit in the grid; two connect paths.
  Cost S. Risk medium (UX contradicts "never asks").
- B3 Pre-fetch with `ssh-keyscan`, show fingerprint, vr-ide appends to known_hosts itself. Pros: dialog before ssh
  runs. Cons: writes the user's known_hosts outside ssh, a second network path, hashed-hosts format. Cost M. Risk high.
- **Recommended: B1**, run from [Test connection] in the form so later opens are silent: the only option that keeps
  the "never asks again" promise without a second login.

(c) Secret store and the no-Secret-Service fallback (with askpass: the child reads the secret, never argv/env)
- C1 `keyring` (sync Secret Service, blocking, fits the thread model) + fallback kernel keyutils session keyring:
  nothing on disk; remembered until logout/reboot, then asked once per login session; UI says which store is used.
  Pros: never a plain file, small dependency, sync. Cons: without a Secret Service "never asks again" holds only per
  login session. Cost M. Risk low-medium.
- C2 Secret Service only; none running = not saved, asked at each connect through an IDE password field. Pros:
  simplest, honest. Cons: asks every time on such systems. Cost S-M. Risk low.
- C3 `oo7` with its encrypted file backend. Pros: survives reboot without a daemon. Cons: outside Flatpak the file key
  needs a master password (asks anyway) or sits beside the file (= plain file in effect); async zbus stack. Cost L.
  Risk medium.
- **Recommended: C1**: the user's desktop has a Secret Service, so the goal holds there; keyutils is the best
  non-file fallback. A `SecretStore` trait (get/set/delete) with an in-memory impl keeps tests off the bus. Keys:
  service `vr-ide`, account `<conn id>:password` or `<conn id>:passphrase`; never host/user as the key.

(d) Terminals as editor tabs
- D1 `TabKind { Doc(idx), Term(id) }` in the strip; the `TermTab` stays in `TerminalPanel.tabs` marked
  `placement = Editor` and hidden from the panel's own bar. Pros: reuses refresh, input, selection, fullscreen.
  Cons: every panel walk (bar, ctrl+tab, quit guard, session) must skip editor tabs. Cost M. Risk medium.
- D2 Same `TabKind`, editor terminals in their own `App` list of `TermTab`. Pros: the panel is untouched. Cons:
  duplicated routing and fullscreen state. Cost M-L. Risk medium.
- D3 Terminal as a `Document` kind. Cons: save, dirty, undo, recovery, search all assume text. Cost L. Risk high.
- **Recommended: D1**: least new code; the skip rule is one predicate with a test per walk.

(e) Migration of remote-recent / ssh-recent / session restore
- E1 No import: the list starts empty; legacy `[[ssh]]`/`[remote]` sections still parse and are dropped by `sanitize`;
  old files left untouched. Pros: simplest, matches "only IDE-saved". Cons: a user with old targets re-adds them.
  Cost S. Risk low.
- E2 One-time import of `remote-recent` entries (validated targets, no secrets); never `ssh-recent` (may carry
  ProxyCommand/LocalCommand). Pros: nothing lost. Cons: a target may be a ~/.ssh/config alias (blurs the rule). Cost S-M.
- E3 E2 + auto-connect on restore with the stored secret. Cons: network, host dialogs and lockout risk at start. Cost M.
  Risk high.
- **Recommended: E1**: this machine has no remote-recent and no [[ssh]] session data, so an import moves nothing.
  Restore keeps the saved list (it is its own store) and which connections were open, shown disconnected; connect on
  click (Q1). SSH tabs are never replayed (as `kept_terminals` does today).

(f) Fate of the Places layer (raised by verification)
- F1 Keep `Places`/`PlaceId`/`PlaceFs`/place_table as the registry of LIVE connections (one place per connected
  saved connection); remove only the command surfaces, the login/SshMain tab, the ssh arg line and recent stores.
  Pros: keeps the mismatch trap and the command guard (remote_guard, place_audit) that protect local vs remote files.
  Cons: some place naming stays inside. Cost M. Risk low.
- F2 Delete places and rebuild a Connection model. Cons: re-creates the guard work. Cost L. Risk high.
- **Recommended: F1**: the safety net is the expensive part and it already fits a tree beside local roots.
Fixed by the lens, not reopened: system OpenSSH + `SSH_ASKPASS` (re-exec of the vr-ide binary, `SSH_ASKPASS_REQUIRE=
force`, `NumberOfPasswordPrompts=1`, connection id in the child env, never the secret) over russh/libssh2 (Option B).

## 3. Scope cut (dependency order; SEC = security_sensitive, needs the threat model first)
Precondition: start after LT-CLOSE, LT-ROOT and RM-VRIDE merge (they edit remote lifecycle, explorer and remote_guard).
1. RM-SSH-CMD (client, M): remove slash `ssh`/`remote`/`remote forget`, commands `ssh.connect` + `remote.*`, palette
   rows, `ctrl+f1`, `ssh_fullscreen` + LocalCommand marker, /ssh completion, ssh/args.rs, ssh/config.rs host list
   (keep `ssh -G` in vr-remote), en+vi i18n keys, their tests. Keep places, PlaceFs, helper, protocol.
2. RM-SSH-UI (client, M): remove connect/forget popups, welcome host rows, SshMain/login tabs, `TermTab.ssh` plain-ssh
   sessions, ssh-recent + remote-recent stores; legacy session sections parse-and-drop (E1). Move Forget's helper and
   recovery clean-up behind a function the Remove action will call.
3. SSH-STORE (client, S-M, SEC): `ssh-connections` store in the state dir, 0600 via `create_private_file`, refused if
   group/other-writable; fields id, name, host, port, user, auth, identity_file, start folder, install_id, open/expanded
   folders; validated through `Target`, no free argv words; no secret ever.
4. SSH-SECRET (client, M, SEC): `SecretStore` trait, `keyring` Secret Service impl + keyutils fallback (C1), in-memory
   test impl; `Secret` newtype (redacted Debug, zeroize); secret bound to id + host + user; locked-keyring timeout.
5. SSH-ASKPASS (client + vr-remote, L, SEC): headless master owned by a Connection (vr-ide's own ControlPath always,
   null stdin, no tty), askpass re-exec mode, prompt classes (password / passphrase for a named key / host-key
   confirm / other = refuse), one attempt then stop, IDE socket for the host-key dialog (B1), changed-key error,
   reconnect supervisor reuses it with a retry cap; ssh stderr sanitized before display, never logged raw.
6. SSH-EXPLORER (client, M-L, UI): "SSH" section, root rows with states, context menu, add/edit form with Test
   connection, empty state; a connected root maps to a place (F1); Remove = secret + store + clean-up.
7. SSH-TABS (client, M, UI): `TabKind` strip (D1), helper PTY tab re-keyed to connection (A1), fullscreen on open via
   ssh_view (status row from the saved fields only), one per connection + New terminal, close keeps, Disconnect closes
   tabs then helper then master; quit guard counts live connections.
8. SSH-RESTORE (client, S): session keeps open connection ids + expanded folders, restored disconnected (E1/Q1).
9. SSH-TESTS (tests, M, SEC): fake-ssh askpass mode (calls `$SSH_ASKPASS`, checks the secret arrives only on its
   stdout; /proc cmdline+environ of ssh and askpass hold no secret), host-key prompt + changed-key cases, e2e_sshd
   with password auth, remote_guard re-pointed to "a live connection + an SSH tab" (drop slash/LocalOnly premises that
   no longer exist), snapshots and i18n parity. Per CLAUDE.md: one build + full test run after the batch.
Server side (vr-server, vr-proto): no change expected; PTY, fs and install paths are reused as they are.

## 4. Open questions for the user (leader takes the Recommended answer while the user is away)
Q1. After vr-ide restarts, should connections that were open reconnect by themselves (secrets are saved), or show as
    disconnected until clicked? Recommended: disconnected until clicked (no network, host dialogs or lockout at start).
Q2. On a system without a running keyring service: keep the secret for the current login session only (asked again
    after reboot), or ask at every connect? Recommended: login session only (kernel keyutils, never a file).
Q3. The list never shows ~/.ssh/config hosts, but should that file's settings for the host (ProxyJump, IdentityFile,
    User) still apply when vr-ide connects to a saved host? Recommended: yes, ssh reads it as usual; vr-ide only forces
    its own control socket so Disconnect works.
