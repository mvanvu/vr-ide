# Plan — REQ-SSH2: SSH as an explorer tool

Board: 02_tasks-ssh2.md. Drafted by an opus planner (read-only), checked and approved by the leader while the user is away (D-SSH2-6).

## Overview
Saved SSH connections live in a new vr-ide module `ssh_conn`. Each starts a headless OpenSSH master (in vr-remote) that answers prompts through a re-exec of the vr-ide binary as `SSH_ASKPASS`; only the IDE reads the secret store (D-SSH2-3). A connected entry becomes a place (F1); its tree and editor-strip terminal tabs reuse places, PlaceFs, the helper PTY and the supervisor. Old surfaces go first: plain `/ssh` (FR-25), `remote.*` commands, the popup, login tabs, recent stores, `ssh_fullscreen`. UI rows are built on the in-process contract (`ssh_conn::model` states/events set by tests), wired in S2-19. Between S2-3 and S2-19 master has no SSH entry point: no release tag or apt publish in that span.

Facts found while planning: `keyring` 4.2 split into keyring-core + store crates, default v1 pulls an async zbus client (against SEC-S2-29) → S2-1 decides. i18n has `every_english_entry_is_used`; docs/commands.md must equal the /help table (slash_tests). vr-ide tests do not use fake-ssh yet; vr-remote enables its testkit feature by depending on itself.

## Reused
Target::parse rules (ssh/mod.rs), create_private_file (recovery.rs), ControlMaster folder checks (control.rs), process::spawn/run, install::connect/start_helper, Backend/SshBackend/Link/PlanRequest/HelperSource/error_text (remote/connect.rs, kept by S2-4), Forget clean-up behind a function (S2-4), spawn_remote (helper PTY, SEC-R19), ConfirmDialog, PromptDialog, LineInput, button_rows, explorer fit/status_line, safe_text::sanitize, kept_terminals skip rule.

## New files
vr-ide `ssh_conn/{mod (Ssh state + tick), model (contract), store, secret_store, askpass, askpass_child, attempt, registry, lifecycle, connector, actions}.rs` + `*_tests.rs` beside each; `commands/ssh_form.rs`, `ui/ssh_form.rs` (S3), `commands/ssh_dialogs.rs` (S4, S5, S7–S10); `i18n/ssh/{en,vi}_{explorer,form,dialogs,tab,session}.toml`; tests `tests/{askpass_child,ssh_sources,ssh_e2e}.rs`; vr-remote `src/ssh/master.rs`, `tests/master.rs`.

## Data model
- Store `<state>/ssh-connections` (TOML, 0600, temp + fsync + rename under flock): `version = 1`, `pending_delete = ["<id>"]`, `[[connection]]` id (32 hex), name (1–64 printable), host, port (1–65535), user (opt), auth = default|password|key, identity_file (absolute, key only), start_folder (opt, absolute), has_password, has_passphrase. Refused at load: symlink, foreign uid, mode & 0o022, > 256 KiB, > 128 entries. Never a secret, never an install id.
- Secret value in keyring: `binding[32] || secret`; binding = sha256(id, host, port, user, auth tag, identity path when passphrase). Secret Service attrs `service=vr-ide`, `account=<id>:password|<id>:passphrase`, label without host/user. keyutils: user key `vr-ide:<id>:<kind>`, possessor-only, session keyring.
- session.toml: `[ssh_conn] open = ["<id>"]`, `[ssh_conn.expanded] "<id>" = [server paths…]` (≤ 256 per id); old `[[ssh]]`/`[remote]` dropped by removing the fields (serde ignores; no retired-name code, USER-22).
- Locks `<state>/ssh-locks/<id>` (flock per attempt, one attempt per id across windows). Socket folder `<state>/cm/<pid>-<hex>/` with `m` (control) and `askpass` (0600).

## Contracts
### ssh_conn::model (S2-5)
- `ConnId([u8;16])` Display 32 lowercase hex, strict FromStr, getrandom.
- `AuthKind { Default, Password, Key { identity: PathBuf } }`; `SecretKind { Password, Passphrase }`.
- `SavedConnection { id, name, host, port: u16, user: Option<String>, auth, start_folder: Option<PathBuf>, has_password, has_passphrase }`.
- `Secret(Zeroizing<Vec<u8>>)`: Debug `Secret(***)`; no Clone/Display/Serialize; compile_fail doc-test proves no Serialize. `StoredSecret { binding: [u8;32], secret: Secret }`.
- `StoreKind { SecretService, SessionKeyring, RunKeyring, None }`; `StoreError { Locked, Denied, Timeout, Absent, Other(String /*sanitized*/) }`.
- `trait SecretStore: Send + Sync { kind(); get(&ConnId, SecretKind) -> Result<Option<StoredSecret>, StoreError>; set(&ConnId, SecretKind, &StoredSecret) -> Result<(), StoreError>; delete(&ConnId, SecretKind) -> Result<(), StoreError> }`.
- `Busy { Connecting, HostKey, Keyring, Copying { percent: u8 }, StartingHelper, Reconnecting { n: u8 } }` (n of 3).
- `Fail { Offline, Rejected(Rejected::{Password, Key, Passphrase}), HostKeyUnknown, HostKeyChanged { hint: String }, HostKeyCheckFailed, KeyringLocked, SecretMismatch(SecretKind), InvalidEntry, SshTooOld { version: Option<String> }, OtherWindow, NeedsInput { jump: bool }, Unreachable, NoKeyring, ServerNotSupported, HelperFailed }`.
- `ConnState { Idle, Busy(Busy), Connected { place: PlaceId }, Failed { fail: Fail, details: Option<String> /* ≤ 512 B, sanitized, one line */ } }`.
- `SshAction { Add, Connect, Retry, Stop, Disconnect, NewTerminal, Edit, Details, Remove }`, `pub const ALL_ACTIONS: [SshAction; 9]`; `Started { User, Automatic }`.
- `ConnEvent { State(ConnId), AskHostKey { id, attempt: u64, key_type, fingerprint }, AskSecret { id, attempt, kind, why: AskWhy::{Session, Run, Locked, KeyringAfterMismatch} }, TestDone { form: u64, result: Result<TestOk { user, host, root_warning: bool }, (Fail, Option<String>)> }, Notice(NoticeKind, ConnId) }`.
- `TermId(u64)`; `Placement { Panel, Editor(ConnId) }`.
### Registry / attempt (S2-10, S2-11; free fns on &mut App)
`ssh_conn::connect(app, id, Started)`, `retry`, `stop`, `test(app, form: u64, entry, typed: Option<Secret>)` (own short-lived master), `answer_host_key(app, id, attempt, accept)`, `answer_secret(app, id, attempt, Option<Secret>)`, `disconnect(app, id)` (tabs → helper ≤ 2 s → `-O exit` → wait ≤ 2 s → SIGTERM pgroup → 2 s → SIGKILL → remove socket folder), `remove(app, id) -> Result<(), RemoveError>` (disconnect → delete both secrets → remove entry → Forget clean-up; failed delete → pending_delete), `disconnect_all(app)` (quit, reload), `take_events(app) -> Vec<ConnEvent>`, `list(app) -> &[ConnView { entry, state, tabs: Vec<TermId> }]`. Caps: 16 live connections (MAX_SESSIONS), 16 tabs per connection, one pending host-key question per connection.
### Askpass (S2-9)
Master env only: `SSH_ASKPASS=<exe per spike>`, `SSH_ASKPASS_REQUIRE=force`, `VR_IDE_ASKPASS_SOCK=<cm dir>/askpass`, `VR_IDE_ASKPASS_TOKEN=<32 hex>`. Child → IDE `<token>\n<prompt>` (≤ 8 KiB), shut write; IDE → child `Y<secret|"yes">` or `N`, close; child prints reply + `\n`, exit 0, or exit 1 with empty stdout/stderr. `AskpassServer::start(cm_dir)`, `register(token, master_pid, attempt)`, `unregister(token)`, `poll() -> Vec<Prompt { attempt, class: PromptClass, reply: Replier }>`; per client SO_PEERCRED uid, peer ppid = master pid, constant-time token compare, 5 s read limit, ≤ 8 clients. `classify(prompt, entry, g_host) -> PromptClass { Password, Passphrase, HostKey { key_type, fingerprint }, Other }` from the spike table; fingerprint must match `SHA256:[A-Za-z0-9+/]{43}`.
### vr-remote master (S2-6)
`MasterAuth { Default, Password, Key(PathBuf) }`; `MasterSpec { auth, connect_timeout, env }`; `master_argv(cm, ep, spec, ver)` = `-o ControlMaster=yes -o ControlPath=<own> -o ControlPersist=no -o BatchMode=no -o NumberOfPasswordPrompts=1 [-o ForkAfterAuthentication=no when ver ≥ 8.7] -o ConnectTimeout=<n> <auth words> -N <target>`; `ssh_version(ep)` (< 8.4 refused); `spawn_master(ep, cm, spec)` on one long-lived spawner thread (PDEATHSIG tied to the forking thread), setsid, stdin /dev/null, own pgroup, PR_SET_PDEATHSIG(SIGTERM); `Master { pid(), wait_up(cm, ep, deadline, cancel) -> Result<(), MasterExit>, end(ep, cm), stderr_tail() /* never logged */ }`; `MasterExit { HostKeyChanged, HostKeyFailed, AuthFailed, Refused, Timeout, ForkedAway, Other(Option<i32>) }`; `ControlMaster::plan_owned(state, runtime)` ignores the user's ControlPath; `sweep_stale(state, runtime)`; FORBIDDEN += GlobalKnownHostsFile, UpdateHostKeys (17); BACKOFF 3 entries (SEC-S2-19 supersedes SEC-R17); `Connector::restart_master(&mut self, stop) -> Result<(), FailReason>`, `FailReason::Login(LoginStop { AuthFailed, HostKeyUnknown, HostKeyChanged, KeyringLocked, NeedsInput, Other })`.
### UI seams
`Row.ssh: Option<SshRowKind { Header, AddRow, StoreError, Connection(ConnId), Status(ConnId), FolderError }>`; `explorer_menu::Item.action: MenuAction { Command(&'static str), Ssh(SshAction, ConnId) }` (with Default so tests/remote_guard.rs compiles unchanged); `App.editor_term: Option<TermId>` (strip = documents, then editor terminals in open order); `place_table::Where::Local` (panel terminal commands always local, never refused, A12); `ssh_ui::notice(app, NoticeKind, &ConnId)` (S2-15).

## Decisions
| ID | Choice | Why |
|---|---|---|
| P1 | Remove first (S2-2…S2-4) | research slices 1–2, SEC-S2-26; less code to read; no-SSH window closed inside the batch |
| P2 | master in vr-remote ssh/master.rs | FORBIDDEN, argv, process rules live there (SEC-R25) |
| P3 | secret crates decided by S2-1; proposal keyring-core 1.1 + dbus-secret-service-keyring-store (crypto-rust) + linux-keyutils-keyring-store, default features off | zbus brings an async executor (SEC-S2-29); libdbus is sync |
| P4 | test store cfg(test) only | SEC-S2-5: no mock backend in release |
| P5 | strip = documents then editor terminals + editor_term | keeps D1; app.docs/active unchanged; S6-b |
| P6 | one i18n file per task under i18n/ssh/, loaded after en/vi; duplicate key = load error | unused-key test + parallel tasks |
| P7 | reconnect 3 tries | AC-10, SEC-S2-19 |
| P8 | master gone → automatic restart_master, no dialog/S9; host-key or secret question stops it | SEC-S2-17/19 |
| P9 | LIFE pack n-a | AC-11, SEC-S2-10 require hard delete |
| P10 | AC-14 grep is a qc command, names in the brief | USER-22: no removed names in tests |
| P11 | Where::Local with A12 folder rule | D-SSH2-5 |
| P12 | Test connection uses its own short-lived master; typed secret in memory until Save/Cancel | SEC-S2-21 |
| P13 | be = logic/processes, fe = screens/visible surfaces | single-binary TUI |

## Integration points (one owner each; others must not edit)
- lib.rs module lines + ssh_conn/mod.rs submodule lines: S2-5 (S2-2/S2-4 only remove test-module lines).
- app.rs: S2-5 adds `ssh` + tick hook; S2-16 adds `editor_term`; nobody else changes the struct (S2-2/S2-3 only remove).
- event_loop.rs, ui/mod.rs: S2-5 hook lines.
- main.rs: S2-9 only (askpass checked before every other dispatch).
- Cargo.toml (workspace), crates/vr-ide/Cargo.toml, Cargo.lock: S2-5 only. vr-remote/Cargo.toml: S2-6 (rustix features only).
- i18n en/vi.toml (old keys only): S2-2 → S2-3 → S2-4 → S2-13 → S2-15 → S2-18; new keys only in each task's i18n/ssh/* file.
- place_table.rs: S2-2 → S2-3 → S2-17. tests/remote_guard.rs: S2-2 → S2-3 → S2-4 → S2-24. session.rs: S2-2 → S2-4 → S2-16 → S2-18. commands/terminal.rs: S2-2 → S2-4 → S2-16 → S2-17. docs/commands.md: S2-2 → S2-3. docs/keymap.md: S2-2 (l.176) → S2-3 (l.77) → S2-23 (§K). vr-config: S2-2 → S2-3. remote/{mod,lifecycle}.rs, places.rs: S2-3 → S2-4 → S2-10 → S2-11.
- remote_guard runs once per vr-ide row at merge only (D173, ~30 min).

## Coverage
AC-1 S2-3/13/24 · AC-2 S2-7/14 · AC-3 S2-8/9/10/15 · AC-4 S2-9/10/12/15 · AC-5 S2-6/10/15 · AC-6 S2-9/10/13 · AC-7 S2-13/17 · AC-8 S2-16/17 · AC-9 S2-6/11/17 · AC-10 S2-6/11/13/17 · AC-11 S2-8/11/14/15 · AC-12 S2-18 · AC-13 S2-17/24 · AC-14 S2-2/3/4/23. Screens: S1/S2 → S2-13, S2-20; S3 → S2-14, S2-21; S4/S5/S7/S8/S9/S10 notices → S2-15, S2-21; S10 guards → S2-18, S2-21; S6 → S2-16/17/22. Every ConnEvent has a client row (AskHostKey/AskSecret/Notice → S2-15, TestDone → S2-14, State → S2-13), routed by S2-19.

## ETA basis (minutes per row, one clean round incl. review + qc)
S2-1 60 · S2-2 120 · S2-3 120 · S2-4 150 · S2-5 60 · S2-6 180 · S2-7 90 · S2-8 150 · S2-9 180 · S2-10 180 · S2-11 180 · S2-12 120 · S2-13 180 · S2-14 150 · S2-15 150 · S2-16 150 · S2-17 150 · S2-18 120 · S2-19 150 · S2-20 90 · S2-21 120 · S2-22 60 · S2-23 60 · S2-24 210 · S2-25 150 · gate ~90. ~55 agent-hours; critical path ~23 h wall before fix rounds.

## Risks
1. All of slice 5 rests on S2-1: if ssh does not route the host-key confirm through askpass with SSH_ASKPASS_REQUIRE=force and no tty, B1 fails → S4 design change goes to the user (held), not a guess.
2. keyring 4.x split: if keyring-core cannot tell Locked from Absent or bound the unlock wait, S2-8 builds on dbus-secret-service + linux-keyutils directly (+~60 min); libdbus becomes a .deb runtime dependency (shlibdeps).
3. Real-sshd password e2e likely needs root/PAM → AC-3 password proven by fake-ssh + real-sshd passphrase test (qc accepts per S2-1 finding).
4. No SSH entry point on master S2-3…S2-19 (~15 h): hold any release/apt publish.
5. remote_guard sweep runtime grows (heavy_slots 2): S2-24 may split the sweep.
6. S2-10/S2-11 are the biggest logic rows: if S2-10's developer passes ~200k before DONE, split Test-connection and the per-id lock out before briefing S2-11.
7. Auto-reconnect stops at `keyring locked · Retry` when a secret is needed and not cached (SEC-S2-19, accepted per D-SSH2-5).
8. USER-22 vs SEC-S2-26 fixture: resolved by D-SSH2-6 (fixture uses a neutral unknown file name, no removed store name).
