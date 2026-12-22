# Threat model: REQ-SSH2, SSH as an explorer tool (saved connections, stored secrets, askpass)

Task SSH2-TM. Inputs: `01_spec-ssh2.md` (AC-1..14), `00_research-ssh2.md` (A1/B1/C1/D1/E1/F1, slices 1-9),
`00_research/tech-ssh2.md`, D-SSH2-1/D-SSH2-2, `02_threat-model-remote.md` (SEC-R1..R29, SEC-S1..S9 close-out),
`02_threat-model-ra.md`. Code read only to anchor seams: `crates/vr-remote/src/ssh/argv.rs` (`FORBIDDEN`, `login`,
`channel`, `SshEndpoint::command`), `crates/vr-remote/src/ssh/control.rs` (`plan`, `private_dir`, `check_private`,
`close`), `crates/vr-remote/src/ssh/process.rs` (stderr tail), `crates/vr-ide/src/ssh/mod.rs` (`Target::parse`),
`crates/vr-ide/src/recovery.rs` (`create_private_file`, panic hook), `crates/vr-ide/src/reload.rs` (reload = exec in
place), `crates/vr-ide/src/main.rs` (dispatch order). No plan exists yet; component names are proposals.

What changes the security argument: until now vr-ide never read, stored or relayed a password (the user typed it into a
visible ssh login tab). REQ-SSH2 reverses that: vr-ide stores passwords and key passphrases, hands them to a headless
`ssh` through an askpass re-exec, and answers host-key questions from its own UI. The new attack surface is the secret
path (store → IDE → askpass → ssh), the askpass↔IDE socket, prompt classification, and the headless master's lifetime.

## Attackers
RA1..RA6 of `02_threat-model-remote.md` still apply (other users on the server, hostile server, hostile workspace
content, same-uid programs, network, vr-ide's own bugs). Added or sharpened:
- **SA1 hostile or compromised target server** (RA2) during the auth phase: sends a pre-auth banner and keyboard-
  interactive prompt text of its choice, may imitate local prompts ("Enter passphrase for key ...") to phish the key
  passphrase, may demand extra rounds to burn attempts.
- **SA2 network MITM on a first connect or after a key change**: presents its own host key; wins if the user accepts a
  fingerprint by accident or a "continue" path exists.
- **SA3 other local users**: can list processes (`ps` argv), probe world-reachable sockets and files, never read 0600/
  0700 objects.
- **SA4 same-uid local programs** (RA4/A6): can read the unlocked Secret Service collection, the session keyring,
  `/proc/<pid>/environ|cmdline|mem` of dumpable same-uid processes, the store file, and use any live ControlMaster
  socket. Damage is bounded, not prevented; vr-ide must not widen it (no new oracle, no file copy of a secret, no
  socket that hands secrets to any caller).
- **SA5 a jump host / ProxyCommand from the user's `~/.ssh/config`** (Q3: config still applies): a different machine
  whose ssh prompts also reach `SSH_ASKPASS`.
- **SA6 vr-ide's own bugs**: sending the saved password to the wrong host after an edit, a retry loop that locks the
  account, an orphan authenticated master, a secret in a log, snapshot or panic message, a remote tab treated as local.

## Assets
| ID | Asset |
|----|-------|
| SA-1 | Stored SSH passwords and key passphrases (the account itself; a passphrase also unlocks a key valid on other hosts). |
| SA-2 | The user's SSH account availability: lockout by fail2ban / pam_faillock / sshd MaxAuthTries after wrong attempts. |
| SA-3 | Host-key trust: `~/.ssh/known_hosts` content, and the decision to trust a new or changed key. |
| SA-4 | The live authenticated ControlMaster socket (anyone who can connect to it gets a shell as the user on the server). |
| SA-5 | The saved-connection store: which host a secret goes to, what argv ssh receives. |
| SA-6 | The vr-ide UI as a trusted surface: dialogs, row states, tab titles, status row must not be server-authored. |
| SA-7 | Local files and local code execution vs remote (RS-1/RS-6 of the remote model): an SSH tab or remote tree never drives a local action. |
| SA-8 | Local resources: processes (ssh master, askpass, helper), sockets, keyring entries; nothing left behind. |

## Trust boundaries & data flows
| ID | Flow |
|----|------|
| SF1 | Add/Edit form (user) → validation → store file `<state>/ssh-connections` (no secret) + SecretStore (Secret Service over D-Bus, or kernel keyutils). |
| SF2 | Connect / Test / Retry (user) → IDE spawns headless master `ssh … -N <target>` (setsid, stdin /dev/null, env with `SSH_ASKPASS`, socket path, one-time token) → network → sshd. |
| SF3 | ssh → askpass child (vr-ide re-exec, argv[1] = prompt text, partly server-authored) → unix socket in the 0700 window dir → IDE (classify, grant / refuse / show host-key dialog) → askpass stdout → ssh. |
| SF4 | Master stderr (local ssh text + server banner) → IDE row state and error text. |
| SF5 | Hidden channels over the master (`ControlMaster=no`, `BatchMode=yes`): probe, install, helper start (SEC-R1..R5 unchanged) → helper protocol → explorer tree, remote docs, PTY. |
| SF6 | SSH terminal tab in the editor strip = helper PTY channel (A1) → local emulator, fullscreen view with vr-ide's status row. |
| SF7 | Disconnect / Remove / quit / reload / crash: tabs → helper → master → socket dir; Remove also secret + store + Forget clean-up. |
| SF8 | Drop → supervisor reconnect (n/3) → SF2/SF3 again without the user. |
| SF9 | Session restore: open connection ids + expanded folders → disconnected rows; no network until a click. |
| SF10 | Command routing: palette, keys, slash, explorer menu, editor-strip focus → local or the connection's place (remote_guard / place_table). |

Boundaries: user ↔ IDE (form, dialogs) | IDE ↔ secret store (D-Bus / kernel, same uid) | IDE ↔ ssh and askpass
(argv, env, socket, pipes; same uid) | ssh ↔ network ↔ sshd (host key) | sshd ↔ helper (SEC-R*). Prompt text arriving at
askpass and everything on master stderr is untrusted input (SA1).

## Threats (STRIDE per flow)
| # | Flow | Threat | Cat. | L | I | Mitigation → SEC-S2 |
|---|------|--------|------|---|---|------|
| ST-1 | SF1 | Secret written to the store file, session.toml, a temp file, a FIFO or an encrypted file whose key sits beside it. | I | M | H | 2, 5 |
| ST-2 | SF1 | Fallback silently downgrades a locked/denied Secret Service to keyutils or a file; keyutils key readable by other sessions of the uid. | I | M | M | 6, 7 |
| ST-3 | SF1 | Host/user/identity/start folder/name carry option or token injection: `-oProxyCommand=…`, whitespace, `%r`/`%h` with a config ProxyCommand (CVE-2023-51385 class), `$(…)`, newline, BIDI/ESC in the name spoofing UI. | E/S | M | H | 3 |
| ST-4 | SF1 | Store file group/other-writable or a symlink → another local user rewrites host for a saved id → password sent to their server. | T | L | H | 1, 9 |
| ST-5 | SF1/SF3 | Edit changes host/port/user (or a missed delete, or a tampered store) and the old password is sent to the new host. | I | M | H | 9 |
| ST-6 | SF1/SF7 | Remove leaves the secret in the keyring (locked at that moment); a new connection with a reused id inherits it. | I | M | M | 4, 10 |
| ST-7 | SF2 | Secret in argv or env of ssh/askpass (`ps`, `/proc/*/cmdline|environ`), or askpass token/socket vars leak to local terminals, hidden channels or `SendEnv`. | I | M | H | 12 |
| ST-8 | SF2 | Master gets a controlling tty and prompts inside vr-ide's own terminal (reads the user's keystrokes, corrupts the TUI); old ssh (< 8.4) ignores `SSH_ASKPASS_REQUIRE`. | I/D | M | H | 13 |
| ST-9 | SF3 | Askpass entry point becomes a secret oracle: any same-uid or other-session process runs `vr-ide` in askpass mode, or connects to the socket, and gets a secret. | I | M | H | 11, 15 |
| ST-10 | SF3 | Server-authored keyboard-interactive text imitates `Enter passphrase for key '…'` or a host-key question → passphrase sent to the server, or a fake "host key accepted" dialog. | S/I | M | H | 13, 16, 17 |
| ST-11 | SF3 | Jump host / ProxyCommand ssh asks for its own password and receives the target's saved password. | I | M | H | 15, 16 |
| ST-12 | SF3 | Password given to a passphrase prompt or vice versa; second prompt in one attempt answered again (double attempt counts toward lockout). | I/D | M | M | 16, 19 |
| ST-13 | SF3 | Host-key dialog shows prompt text (ESC/BIDI, fake host), auto-accepts, accepts on a stray Enter while the user types in a terminal, or pops up during an unattended reconnect. | S | M | H | 17 |
| ST-14 | SF4 | Changed host key gets an accept/continue path; vr-ide writes known_hosts itself or runs `ssh-keygen -R`. | S/T | L | H | 18 |
| ST-15 | SF4 | Raw ssh stderr / server banner rendered (escape injection, spoofed vr-ide text) or logged. | S/I | M | M | 20 |
| ST-16 | SF8 | Reconnect loop with a wrong stored password, or unlock prompts in a loop, or two windows connecting the same id at once → account locked. | D | M | H | 19 |
| ST-17 | SF2 | User's `~/.ssh/config` ControlPath/ControlPersist/ForkAfterAuthentication makes the master shared, persistent or forked away → Disconnect cannot end it. | E/D | M | M | 14, 13 |
| ST-18 | SF7 | Orphan authenticated master after vr-ide crash, SIGKILL, panic or reload (exec in place, reload.rs:16); socket usable by any same-uid process; askpass waits forever. | E/D | M | H | 21, 22 |
| ST-19 | SF7 | Tab close ends the master; Disconnect ends the master before the helper/tabs (helper sees EOF, orphan PTYs on the server for 60 s grace). | D | M | M | 21 |
| ST-20 | SF6 | SSH tab title/status row spoofed by remote OSC, links in the SSH tab open local paths, remote env/credentials sent. | S/E | M | H | 24 |
| ST-21 | SF10 | A command with focus on an SSH editor tab acts locally (new terminal cwd, reveal, run file, search scope, git) on the same path. | T/E | M | H | 25 |
| ST-22 | SF10 | A removed SSH command survives as a hidden path (user keymap name, legacy session section, old recent file with ProxyCommand, reload handover, CLI arg) and spawns ssh. | E | L | M | 26 |
| ST-23 | all | Secret in logs, panic output, test snapshots, `Debug` of a struct, UI mask that reveals length, undo history, clipboard. | I | M | H | 8, 20, 28 |
| ST-24 | SF9 | Restore auto-connects or touches the keyring at start (unlock prompt, lockout, LocalCommand from config without the user). | D/E | L | M | 23 |
| ST-25 | all | New dependencies (keyring, D-Bus client, zeroize) bring an async runtime, a file backend or a known CVE. | T | L | M | 29 |
| ST-26 | SF2/SF6 | Resource exhaustion: unbounded connections, tabs, socket clients, pending dialogs. | D | L | L | 30 |

## Automated abuse (scrapers, bots, AI crawlers/agents)
| Flow | Applies? | Note |
|------|----------|------|
| All | No public flow | No listener reachable from the network. The askpass socket is a unix socket in a 0700 per-window dir, local and same-uid only (SEC-S2-15). Retry/lockout bounds against the user's own servers: SEC-S2-19. |

## Carry-over of earlier IDs
- **Carried unchanged** (server side, protocol and local persistence are untouched; vr-server and vr-proto unchanged):
  SEC-R1, R2, R3, R4, R5, R6, R7, R8, R9, R10, R11, R12, R13, R14, R15, R16, R18, R19, R20, R21, R22, R23, R26, R27,
  R28, R29 (with the FR-14 credit amendment). SEC-S1 (typed `At`/`PlaceFs`), SEC-S2 (cross-place keys), SEC-S9 (source
  audit + mismatch trap + sweep) carry; their tests stay green.
- **Carried, re-keyed**: SEC-S3 (place_table: every command has a row; the premise becomes "a live connection", see
  SEC-S2-25); SEC-S6 (server terminal starts in its place's folder; the plain-ssh-tab half is retired with the plain
  tab); SEC-S7 (one live place per connection id, each with its own master and socket).
- **Superseded**: SEC-R17 → SEC-S2-19/23 (3 attempts, auth failure stops, restore never connects); SEC-R24 → SEC-S2-13/14
  (vr-ide's own ControlPath always, `ControlPersist=no`, headless master); SEC-R25 amended by SEC-S2-13 (the word list
  stays and grows; the master is no longer visible, so it runs `BatchMode=no` with askpass, every other call keeps
  `BatchMode=yes`); SEC-S4 → SEC-S2-21; SEC-S5 → SEC-S2-23; SEC-S8 → SEC-S2-3/24.
- **Retired**: FR-25 `/ssh` SEC-S1..S18 (plain ssh tabs, LocalCommand marker) go with the removed surface (slices 1-2).
  SEC-RA-* (`02_threat-model-ra.md`): the Tailscale share feature is not in the code (no `tailscale` in `crates/`), so
  none applies here.

## Security requirements for implementation
"Blocker" = the slice that introduces the component ships the requirement and its test in the same merge. Tests use
the in-memory `SecretStore`, `vr-remote/tests/bin/fake-ssh` extended with an askpass mode, and `e2e_sshd` where sshd
exists (skip with a visible reason otherwise). Canary strings: `CANARY-PW-7f3a` (password), `CANARY-PP-91c2`
(passphrase).

### Store (slice 3)
- **SEC-S2-1 (store file integrity) — blocker.** Slice 3. `<state>/ssh-connections` is written by temp file
  (`create_private_file`, 0600, same dir) + fsync + rename under an advisory lock; on load it is refused (row list
  shows one error, file left untouched, never overwritten) when it is a symlink (`O_NOFOLLOW`), not a regular file, not
  owned by the uid, `mode & 0o022 != 0`, larger than 256 KiB or holding more than 128 entries.
  Check: unit tests with umask 022 → mode 0600; pre-set 0664, 0646, symlink, foreign-uid seam, 300 KiB → refused and
  the file's bytes unchanged.
- **SEC-S2-2 (no secret in the store or session) — blocker.** Slices 3, 4, 8. The entry type has no secret field;
  `Secret` implements neither `Serialize` nor `Display`; the store holds at most a `has_secret` flag.
  Check: save a connection with the canary password and passphrase → canaries absent from every file under the temp
  state, config and recovery dirs and from session.toml; compile-fail test that `Secret: Serialize` does not hold.
- **SEC-S2-3 (field validation, no option injection) — blocker.** Slices 3, 6. Validated at form save AND at store
  load (a bad loaded entry shows "invalid entry", never connects): host and user with `Target::parse` rules (ASCII,
  no leading `-`, no whitespace/control/`%`/`$`/quotes/backtick/`;`/`/`/`\`, user ≤ 64, host ≤ 253, IPv6 bracketed
  with hex/`:`/`.` only); port 1-65535; identity file absolute, ≤ 4096 bytes, no NUL/control/newline, passed only as
  the separate argv word after `-i`; start folder empty (= remote home) or absolute, no NUL/control, ≤ 4096 bytes,
  sent only as a helper protocol root field, never in an ssh argv word or a remote command string (SEC-R3); name
  1-64 printable characters, no control/BIDI/zero-width (safe_text rules). The ssh target words come only from
  `Target` built from these fields; no free argv text exists anywhere in the form.
  Check: table test of `-oProxyCommand=x`, `a b`, `h%r`, `u;id`, `$(id)`, `x\nHost *`, `ssh://h`, `‮name`, a name
  with ESC → rejected at the form and at load; argv snapshot of a valid entry equals the exact expected word list.
- **SEC-S2-4 (connection id) — non-blocker.** Slice 3. Id = 128 bits from `getrandom`, lowercase hex, unique in the
  store, never reused after Remove; secrets are keyed by id only.
  Check: unit test 10 000 ids unique and 32 hex; remove + add → new id; keyring key names contain no host/user.

### Secret store (slice 4)
- **SEC-S2-5 (secret at rest: keyring only, never a file) — blocker.** Slice 4. Backends: Secret Service (default
  collection; attributes `service=vr-ide`, `account=<id>:password|<id>:passphrase`; label without host, user or name)
  with the encrypted D-Bus session (`crypto-rust`/DH, never `plain`), else kernel keyutils. No file, oo7-file, mock or
  "plain" backend is compiled into a release build.
  Check: `cargo tree -e features -p vr-ide` shows only these backends; feature-gated test against a live session bus
  (ignored in CI) lists the item attributes: no host/user; canary sweep (SEC-S2-28) finds no file holding a secret.
- **SEC-S2-6 (no silent downgrade, locked keyring) — blocker.** Slice 4. keyutils is used only when the Secret
  Service is absent (bus name not owned and activation fails within 5 s). Locked, unlock dismissed or timed out
  (30 s) → error "keyring locked", nothing is stored or read elsewhere, the attempt ends. The form and the row state
  which store holds the secret ("system keyring" / "this login session only").
  Check: fake store returning `Locked` → zero keyutils calls, row error; `Absent` → keyutils write + label snapshot.
- **SEC-S2-7 (keyutils key hygiene) — blocker.** Slice 4. Type `user`, linked into the session keyring, permission
  possessor-only (no user/group/other bits), description `vr-ide:<id>:<kind>`; delete = unlink + invalidate. When no
  session keyring exists (a per-process one would be created), the UI says the secret is kept for this run only.
  Check: test reads the key's permission mask (keyctl describe) = possessor bits only; after delete the lookup fails.
- **SEC-S2-8 (Secret type and secret field) — blocker.** Slices 4, 6. `Secret` newtype: `Debug` prints `Secret(***)`,
  no `Display`/`Serialize`/`Clone`, zeroized on drop (`zeroize`); the form's secret buffer is zeroized on save, cancel
  and close, keeps no undo history, refuses copy/cut, and renders a fixed-width mask that does not reveal the length.
  Check: unit test of `Debug`; snapshot of the form with a 3-char and a 40-char secret is identical; copy command on
  the field leaves the clipboard spy empty.
- **SEC-S2-9 (secret bound to its connection) — blocker.** Slices 4, 6. Binding = (id, host, port, user, auth kind,
  identity file for a passphrase). Edit that changes any binding field deletes the stored secret before the entry is
  rewritten (a newly typed secret is stored after). Each stored secret carries its binding digest (inside the stored
  value, not as a searchable attribute); at grant time the IDE recomputes it from the current entry, and a mismatch
  refuses, deletes the secret and shows "saved password no longer matches this connection".
  Check: edit host, port, user, auth kind, identity file (each) → delete call seen; tamper host directly in the store
  file → no grant, secret deleted, row message.
- **SEC-S2-10 (deletion on Remove) — blocker.** Slices 4, 6. Remove = disconnect (SEC-S2-21) → delete password and
  passphrase → remove the entry → Forget clean-up (helper, recovery copies). A failed delete keeps the entry with the
  error and Retry, or ("remove anyway") records the id in a `pending_delete` list (ids only) retried at each start
  until it succeeds.
  Check: fake store delete error → entry kept or id listed; next start with a working store → delete called, list empty.

### Askpass, master, host keys (slice 5)
- **SEC-S2-11 (askpass mode is first and inert) — blocker.** Slice 5. `main` detects askpass mode (env
  `VR_IDE_ASKPASS_SOCK` set) before any other dispatch: no logger, config, panic hook that writes files, recovery,
  terminal setup or keyring code. It sets `PR_SET_DUMPABLE 0` and `RLIMIT_CORE 0`, sends `{token, prompt}` to the
  socket, and writes only the IDE's reply to stdout (secret or `yes`, plus `\n`), once; nothing to stderr; exit 1 on
  any refusal or error. It never reads the secret store itself (the IDE is the only reader and the only decision
  point). `SSH_ASKPASS` is an absolute path to the running binary (`/proc/<ide pid>/exe` or its resolved path checked
  at start: regular file, not group/other-writable).
  Check: spawn the binary in askpass mode against a test socket in a temp HOME → no file created anywhere under HOME,
  `/proc/<pid>/status` shows dumpable 0, stderr empty; refusal → exit 1, stdout empty.
- **SEC-S2-12 (secret in transit: stdout only) — blocker.** Slice 5. The secret is never in argv or env of ssh,
  askpass or any child. Only the master's env carries `SSH_ASKPASS`, `SSH_ASKPASS_REQUIRE=force`,
  `VR_IDE_ASKPASS_SOCK`, `VR_IDE_ASKPASS_TOKEN`; hidden channels, `-O`/`-G` calls, local terminals and helper PTYs do
  not (SEC-R19 allow-list unchanged). The IDE zeroizes its copy right after the reply is written.
  Check: fake-ssh askpass mode reads `/proc/self/{cmdline,environ}` and the askpass child's → no canary; env snapshot of
  hidden-channel and terminal spawns has no `VR_IDE_ASKPASS_*`/`SSH_ASKPASS*`.
- **SEC-S2-13 (headless master argv and process) — blocker.** Slice 5. `ssh -o ControlMaster=yes -o ControlPath=<own>
  -o ControlPersist=no -o BatchMode=no -o NumberOfPasswordPrompts=1 [-o ForkAfterAuthentication=no when ssh ≥ 8.7]
  -o ConnectTimeout=<n> <auth words> -N <target>`. Auth words: Password → none extra; Key → `-i <file> -o
  PasswordAuthentication=no -o KbdInteractiveAuthentication=no`; Default/agent → `-o PasswordAuthentication=no -o
  KbdInteractiveAuthentication=no`. Spawned with `setsid` (no controlling tty), stdin `/dev/null`, stdout/stderr piped,
  own process group, `PR_SET_PDEATHSIG(SIGTERM)` from a thread that lives as long as the app. ssh older than 8.4
  (`ssh -V`) → saved connections refuse with a clear message. `FORBIDDEN` keeps its 15 words and adds
  `GlobalKnownHostsFile` and `UpdateHostKeys`; `-N` stays master-only. A master that exits 0 while its socket answers
  (forked away by config) is treated as failed: `-O exit`, error.
  Check: argv snapshot per auth kind; argv test asserts no FORBIDDEN word in any spawn of a full connect/reconnect/
  disconnect flow; fake-ssh that opens `/dev/tty` gets ENXIO and never writes to the test's tty; fake `ssh -V` 8.2 →
  refusal, no spawn.
- **SEC-S2-14 (forced own ControlPath) — blocker.** Slice 5. Saved connections always use vr-ide's per-window socket
  (control.rs layout: 0700 dir, lstat/owner checks, ≤ 90 bytes, never /tmp), whatever `ssh -G` reports; the
  `user_control_path → no socket` branch is not used for them. Hidden channels and `-O` use that socket with
  `ControlMaster=no`; Disconnect always sends `-O exit` and removes the dir. At start, stale `<state>/cm/<pid>-*` dirs
  of dead pids are removed after the same lstat/owner checks.
  Check: fake `ssh -G` printing `controlpath ~/.ssh/cm-%C` → argv still holds vr-ide's path; disconnect → shim saw
  `-O exit`, dir gone; stale dir of a dead pid removed, one of a live pid kept.
- **SEC-S2-15 (askpass socket) — blocker.** Slice 5. One unix socket per window, `<window cm dir>/askpass`, mode 0600
  (umask/fchmod before listen) inside the 0700 dir, unlinked on close. Each accepted client must pass all of:
  `SO_PEERCRED` uid == getuid; the peer's parent pid (`/proc/<pid>/stat`) == the master ssh pid registered for the
  token; token = 128-bit random, constant-time compare, valid only while that connect attempt runs (invalidated on
  success, failure, cancel, timeout). One request per client, request ≤ 8 KiB, read timeout 5 s, ≤ 8 concurrent
  clients; anything else → close without reply.
  Check: tests: socket mode 0600 and dir 0700; client with a wrong/expired token, with a peer whose ppid is not the
  master (jump-host shape), with 1 MiB of data, with no data for 6 s → refused/closed and no secret written.
- **SEC-S2-16 (prompt classes and grant policy) — blocker.** Slice 5. The IDE classifies each prompt: Password
  (ssh's `<user>@<host>'s password:` with user/host equal to the entry or its `ssh -G` hostname, or, for auth =
  Password only, a keyboard-interactive prompt matching a password pattern); Passphrase (`Enter passphrase for key
  '<path>':` with path equal to the entry's identity file, canonicalized; auth = Key only); HostKeyConfirm (SEC-S2-17);
  anything else (OTP, "Verification code", unknown text) → refuse with a fixed message. Never a password to a
  passphrase prompt or the reverse; Default/agent never gets a secret. At most one secret grant per connect attempt; a
  second secret prompt in the same attempt is refused.
  Check: table test: server-style kbd text `Enter passphrase for key '/home/u/.ssh/id'` on a Key connection → refused
  (kbd also disabled by argv); jump-host password prompt → refused (ppid); password prompt for another user@host →
  refused; second prompt → refused; Default/agent passphrase prompt → refused.
- **SEC-S2-17 (unknown host key dialog) — blocker.** Slices 5, 6. Shown only for an attempt the user started
  (Connect, Test connection, Retry); an auto-reconnect or anything at start gets a refusal and the row state "host key
  unknown". Only before any secret grant in that attempt. The dialog shows the saved validated host and port (from the
  store, not from the prompt) and the key type and fingerprint parsed by a strict pattern (`SHA256:[A-Za-z0-9+/]{43}`);
  a prompt that does not parse → refuse, no dialog; raw prompt text is never shown. Default focus Cancel, input ignored
  for the first 500 ms, Enter does not accept, 120 s timeout = Cancel. Accept → askpass prints exactly `yes`; ssh writes
  known_hosts; vr-ide never writes or edits known_hosts itself. Cancel → askpass exit 1, known_hosts byte-identical.
  Check: fake-ssh host-key mode: accept → line appended by the shim; cancel → file unchanged; prompt with ESC/BIDI in
  its host part → dialog snapshot shows the saved host; supervisor attempt receiving the prompt → no dialog, state
  "host key unknown"; Enter pressed at 100 ms → still open.
- **SEC-S2-18 (changed host key) — blocker.** Slice 5. Classified from master exit 255 with ssh's local marker
  (`REMOTE HOST IDENTIFICATION HAS CHANGED` / `Host key verification failed.`) before any auth prompt of that attempt.
  Row state blocking; no accept/continue action exists in code; the hint shows `ssh-keygen -R <host>` or
  `ssh-keygen -R '[<host>]:<port>'` built from validated store fields, as text only; vr-ide never spawns `ssh-keygen`.
  Check: fake-ssh changed-key mode → state + hint snapshot, no action besides Edit/Remove; source audit: no
  `ssh-keygen` spawn and no known_hosts write in `crates/`.
- **SEC-S2-19 (lockout bound) — blocker.** Slices 5, 6. Per attempt ≤ 1 secret grant (SEC-S2-16). An attempt that
  ends in auth failure, keyring Locked/denied or a host-key prompt during automation stops all automation for that
  connection (state auth failed / keyring locked / host key unknown) until a user action (Retry, Connect, Edit). A drop
  gets at most 3 reconnect attempts (AC-10), each ≤ 1 grant; any auth failure among them ends the loop at once. Test
  connection counts as an attempt. At most one attempt per connection id runs at a time across vr-ide windows
  (per-id lock file in the state dir).
  Check: fake-ssh "auth fails" after a drop → exactly 1 grant and 1 spawn, then no spawn for 10 min of fake clock;
  network-drop shim → exactly 3 spawns then offline; two windows connecting the same id → second gets "connecting in
  another window".
- **SEC-S2-20 (ssh output never trusted) — blocker.** Slices 5, 6. Master and channel stderr are never logged. The row
  shows a fixed i18n message per class (auth failed, host key unknown/changed, refused, timeout, keyring locked,
  helper error, other); an optional details line is the last ≤ 512 bytes passed through `safe_text::sanitize`, one
  line, labelled as ssh's output. Server banner and keyboard-interactive text never appear in a dialog or a vr-ide
  sentence.
  Check: fake-ssh writes ESC/OSC/BIDI and a canary to stderr → row snapshot has no ESC/BIDI; log file has no canary.

### Lifecycle (slices 5, 7, 8)
- **SEC-S2-21 (ownership and end order) — blocker.** Slices 5, 7. A Connection owns its master (pid + pidfd), helper
  and tabs. Disconnect, Remove, quit: close every tab of that connection → end the helper (Remote drop, wait ≤ 2 s) →
  `ssh -O exit` → wait for the master ≤ 2 s, then SIGTERM, 2 s, SIGKILL to its process group → remove the socket dir.
  Closing a tab never reaches the master. Test connection runs its own short-lived master and ends it the same way;
  a secret typed in the form for Test stays in memory only until Save or Cancel.
  Check: lifecycle test records the event order; after Disconnect no ssh/askpass child of the test process remains
  (`/proc` scan); tab close → master pid still alive; Test → no master left.
- **SEC-S2-22 (no orphan on abnormal end) — blocker.** Slices 5, 7. IDE SIGKILL or panic → master ends (PDEATHSIG);
  askpass ends on socket EOF; reload (exec in place, reload.rs) first disconnects every connection in SEC-S2-21 order
  (or the reload asks like the quit guard and refuses while connections are live); start-up removes stale socket dirs
  (SEC-S2-14).
  Check: fake-ssh master, `kill -9` the IDE → no ssh process of that test within 2 s; reload test → no ssh of the old
  generation remains.
- **SEC-S2-23 (restore and quit guard) — blocker.** Slice 8. Restore shows saved connections disconnected with
  expanded folders remembered: zero ssh spawns, zero SecretStore calls, zero D-Bus unlock prompts until a click; SSH
  tabs are never replayed (kept_terminals). Legacy `[[ssh]]`/`[remote]` sections parse and drop (E1). The quit guard
  names the count of live connections and their tabs.
  Check: session restore test with spawn and SecretStore spies → zero calls; legacy section with `-oProxyCommand=…`
  → dropped, nothing spawned; quit-guard text snapshot.

### Tabs and routing (slices 6, 7, 9)
- **SEC-S2-24 (SSH terminal tab) — blocker.** Slice 7. Helper PTY only (A1; no local `ssh -tt`, no remote `cd`
  string); SEC-R19, R20, R21 hold for editor-placed tabs; the fullscreen status row and the tab title come from the
  saved, validated name and `user@host` only, never from remote titles; links in an SSH tab never open a local path
  (`links.rs` remote check true for editor-strip terminals); SSH tabs are never handed over by reload.
  Check: remote output with OSC 0 `[SSH: bank]` and OSC 52 → title/status snapshot shows the saved name; an OSC 52
  write of at most 1 MiB reaches the clipboard spy, a longer one does not, a read gets no reply (D-FIX5-1; accepted
  risk: a server can replace the clipboard's content); link click on `/etc/passwd` in an SSH tab → no local open;
  reload handover list excludes them.
- **SEC-S2-25 (local vs remote routing re-pointed) — blocker.** Slices 6, 7, 9. Every command that reads "the active
  tab's file or folder" treats a connection's terminal tab as that connection's place, never local. `remote_guard`
  is re-pointed: a window with one live connection, its tree expanded and focus on its SSH editor tab (then on a local
  doc), runs every registered command and menu action; only allowed local programs spawn (ssh, the askpass re-exec),
  no local path equal to the remote tree path (decoy folder) is touched, the `PlaceFs` mismatch trap stays silent;
  place_table has a row for every command; `place_audit` marks stay complete.
  Check: `cargo test -p vr-ide --test remote_guard` green with the new sweep; deleting one place_table row fails a test.
- **SEC-S2-26 (removal leaves no hidden path) — blocker.** Slices 1, 2. No command, palette row, default key, slash
  word, completion, CLI argument, reload handover, legacy session section or old store (`ssh-recent`,
  `remote-recent`: never read again) can start ssh. A user keymap naming a removed command gets the normal unknown-
  command warning and does nothing. The only ssh spawn sites are the Connection module's master, channel, `-O` and
  `-G` calls.
  Check: source-audit test listing every caller of `SshEndpoint::command` / `Command::new` on ssh against an allow-list;
  a state dir with an `ssh-recent` line `-oProxyCommand=touch X` → X never created and the file never opened (spy);
  AC-14 repo grep for the removed names, keys, setting and i18n keys → zero hits.

### Cross-cutting (slice 9 unless stated)
- **SEC-S2-27 (snapshot and fixture hygiene) — non-blocker.** Slice 9. Test fixtures use only canary secrets; no
  insta snapshot contains a canary; secret fields in snapshots render as the fixed mask.
  Check: test greps every `snapshots/*.snap` under `crates/` for `CANARY-`.
- **SEC-S2-28 (canary sweep end to end) — blocker for the batch gate.** Slice 9. One test runs Add → Test → Connect →
  drop → reconnect → Disconnect → Remove at `RUST_LOG=trace` with both canaries, forces a panic on the main thread
  while the form holds a secret, and samples `/proc/<pid>/{cmdline,environ}` of every ssh, askpass and helper child.
  Check: no canary in state/config/recovery dirs, session.toml, logs, captured stdout/stderr, panic output or the
  sampled `/proc` files; the in-memory store's `Debug` has no canary.
- **SEC-S2-29 (dependencies) — blocker.** Slice 4. New crates (keyring or its D-Bus client, zeroize) pinned in
  Cargo.lock; no tokio/async runtime pulled (`cargo tree -i tokio` empty, constraint of the spec); no file backend
  (SEC-S2-5); the project's audit command reports no high/critical advisory; a C dependency (libdbus) is named in the
  packaging notes.
  Check: `cargo tree` and audit output attached to the slice 4 QA report.
- **SEC-S2-30 (caps) — non-blocker.** Slices 5, 7. ≤ 16 live connections per window (MAX_SESSIONS), ≤ 16 PTYs per
  connection (SEC-R29), one pending host-key dialog per connection, askpass socket limits of SEC-S2-15; the 17th is
  refused with a notice; sshd's own channel refusal is shown as its error text (sanitized).
  Check: 17th connect and 17th tab refused with notices.

## Coverage by slice
| Slice | SEC-S2 (blockers in bold) |
|-------|---------------------------|
| 1 RM-SSH-CMD | **26** |
| 2 RM-SSH-UI | **26** (+ Forget clean-up kept callable for **10**) |
| 3 SSH-STORE | **1**, **2**, **3**, 4 |
| 4 SSH-SECRET | **2**, **5**, **6**, **7**, **8**, **9**, **10**, **29** |
| 5 SSH-ASKPASS | **11**, **12**, **13**, **14**, **15**, **16**, **17**, **18**, **19**, **20**, **21**, **22**, 30 |
| 6 SSH-EXPLORER | **3**, **8**, **9**, **10**, **17**, **19**, **20**, **25** |
| 7 SSH-TABS | **21**, **22**, **24**, **25**, 30 |
| 8 SSH-RESTORE | **2**, **23** |
| 9 SSH-TESTS | **25**, 27, **28** |

## Accepted risks
- SA4 same-uid programs can read the unlocked Secret Service collection and the session keyring, register a fake
  `org.freedesktop.secrets`, ptrace a dumpable IDE, read the store file and use a live master socket. vr-ide adds no
  wider path (SEC-S2-11, 15) but cannot prevent these.
- The IDE holds a secret in memory for the length of one grant (zeroized after); swap or a core dump in that window
  may contain it. The IDE itself stays dumpable (debugging, `/proc` tests).
- Without a Secret Service the secret lives only for the login session (or the run, SEC-S2-7); the user is asked again.
- `~/.ssh/config` still applies (Q3): its ProxyCommand, LocalCommand, `Match exec`, `SendEnv`, `StrictHostKeyChecking
  no` run or weaken checks exactly as in a terminal, also on auto-reconnect; `SendEnv` of a wildcard could send the
  one-time askpass token to the server (useless off this machine). A jump host that needs a password or a host-key
  answer is not supported (refused, SEC-S2-16) and must be prepared in a terminal.
- A host key accepted during Test connection stays in known_hosts even if the form is then cancelled.
- A password sent to the genuine, host-key-verified server is seen by that server (inherent to password auth).

## Gaps for the planner (verify in a slice 5 spike before coding the classifier)
- Exact askpass prompt texts on OpenSSH 9.6 (and the oldest supported): password, `(user@host) ` prefix of
  keyboard-interactive prompts, passphrase, unknown-host confirmation through askpass with `SSH_ASKPASS_REQUIRE=force`
  and no tty, whether `SSH_ASKPASS_PROMPT=confirm` is set for it, and that a changed key aborts with no prompt
  (research §0 "unverified").
- `ForkAfterAuthentication` support detection and `ssh -V` parsing for the 8.4 floor.
- keyring crate: keyutils permission mask it sets, behaviour without a session keyring, Secret Service locked/absent
  error kinds and timeouts.
- `/proc/<pid>/exe` as `SSH_ASKPASS` after a package upgrade (binary replaced) vs a resolved path; pick one and test.

THREAT_MODEL_DONE

## Accepted risk (D-SSH2-5)
- SEC-S2-6/9 exception: after a locked keyring, a password the user typed for a user-started attempt stays in memory for that connection until vr-ide closes (zeroized `Secret`, binding digest checked at each grant, dropped on auth failure, on any binding-field Edit and on Remove, never written to disk or another store). Same exposure as the "kept until vr-ide closes" no-keyring case.
