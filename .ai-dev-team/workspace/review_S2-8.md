# Review S2-8 — secret store backends (commit 9c50e15f, base 9c47ae74)

Tools available to the reviewer: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/ssh_conn/secret_store.rs:56-64, :632-656 — AC-3 / SEC-S2-6: "no session bus at all" is not Absent when libdbus falls back to autolaunch, so there is no keyutils fallback in TUI mode on a host without a user bus
Data path: `open()` → `DbusService::connect` → `SecretService::connect_with_connection_timeout` → crate `bus::session_connection`: when `DBUS_SESSION_BUS_ADDRESS` is unset or empty and `$XDG_RUNTIME_DIR/bus` is not a socket the user owns, the crate calls `Connection::new_session()` (libdbus built-in default: `autolaunch:`, with no time limit; dbus-secret-service-4.2.1/src/bus.rs:36-46, 180-209).
Scenario: vr-ide runs in the terminal (`--tui`, or no display; Cargo.toml:10-11) over `ssh` on a server without `dbus-user-session` (no `/run/user/<uid>/bus`), in a container, or in a tty session. libdbus answers `org.freedesktop.DBus.Error.NotSupported` ("Unable to autolaunch a dbus-daemon without a $DISPLAY for X11"; reproduced here with `env -i PATH=… dbus-send --session …`). `NotSupported` is not in `ABSENT_NAMES`, so `map_ss_error` → `StoreError::Other` → `open_with` keeps the Secret Service store (:888). Every later get/set/delete then fails with "keyring error org.freedesktop.DBus.Error.NotSupported": the password can never be kept, and the session/run keyring that AC-3 and the spike ("no bus at all → Absent", 04_dev_S2-1.md row "no bus at all") give for this case is never used. With `DISPLAY` set but no bus (for example `ssh -X`), libdbus instead runs `dbus-launch --autolaunch`, unbounded: the worker hangs, the probe gives `Timeout`, the Secret Service store is kept, every call waits 13 s and then times out, and a stray dbus-daemon can be left running.
Fix: do not add `NotSupported` to `ABSENT_NAMES`. A Secret Service also returns it from `OpenSession` for an algorithm it does not support, and treating that as Absent would be a silent downgrade. Instead, decide "no bus" before calling the crate: in `DbusService::connect`, if not setuid and neither a non-empty `DBUS_SESSION_BUS_ADDRESS` nor a user-owned socket at `$XDG_RUNTIME_DIR/bus` exists, return `SsError::Unavailable` (→ `Absent`) and never let libdbus autolaunch. Put the lookup in a pure function with an injected env getter, and add a unit test for it: unset, empty, `XDG_RUNTIME_DIR` without `bus`, and a regular file at `bus` → Absent; a set address → connect.

No other defect found. Re-read for the brief's failure cases:
- A blocked D-Bus call reaching the UI thread: none in this diff. Every libdbus call runs on the `vr-ide-keyring` worker, and the caller is bounded at 5 + 8 s, or 30 + 8 s after `Prompting`. `open()` is documented as blocking, and `open_in_background` exists. Callers that keep get/set (≤ 38 s) off the UI thread belong to S2-10/S2-14.
- Locked read as Absent: none. `IsLocked`, `Locked` and `Prompt` → `Locked`. A locked item found by `search_items().locked` goes to unlock, never to `Missing`.
- Un-zeroized copies: none in our code. Values sit in `Zeroizing` through Job/Reply/decode; a reply the caller abandoned is dropped (zeroized) inside `SendError`. keyutils reads into a `Zeroizing` buffer. Error texts are fixed strings or filtered D-Bus names. Residual: the crate's own decrypt/encrypt buffers, as the notes say.
- Key readable by other processes: no. The 0x3f000000 mask is set right after `add_key`. The default mask before it is 0x3f010000 (user view, not read). The process keyring is used under `_uid_ses.<uid>`, and a new session keyring is never joined.
- Live test running by default: no. Both live tests are `#[ignore]`, and the locking one is also env-gated. The default keyutils tests use the test process's own process keyring; CI runs on ubuntu-24.04 VMs, not containers.

## Files read
- crates/vr-ide/src/ssh_conn/secret_store.rs (whole, at 9c50e15f)
- crates/vr-ide/src/ssh_conn/secret_store_tests.rs (test list, fixtures :1-50, :140-160, timing tests :560-700, keyutils :840-940, live :1320-1371)
- crates/vr-ide/src/ssh_conn/model.rs :180-222 (Secret, StoredSecret, StoreKind, StoreError, SecretStore)
- crates/vr-ide/Cargo.toml :8-16; .github/workflows/test.yml (runs-on lines)
- dbus-secret-service-4.2.1 src/lib.rs :200-300, src/bus.rs :30-47, :178-215; linux-keyutils-0.2.6 src/key.rs :72-92
- 04_dev_S2-8.md; 02_tasks-ssh2.md row S2-8; 02_threat-model-ssh2.md SEC-S2-5…10, SEC-S2-29; 04_dev_S2-1.md option table + "S2-8" input; decisions.md D-SSH2-12; 01_spec-ssh2.md AC-3, AC-11; 02_plan-ssh2.md (store/unlock grep)

## Rule check S2-8
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | fail | Secret Service round trip and keyutils fallback are correct when the probe says Absent, but with no session bus the probe gives `Other`/`Timeout` (finding 1), so "without one, from the login-session keyring" never happens in TUI mode on such hosts |
| AC-11 | pass | `delete` on both backends (keyutils: search → invalidate → unlink; SS: remove every matching item, Locked → one unlock); `grant` deletes on mismatch; `retry_pending_deletes` per D-SSH2-12 (secret_store.rs:176-204) |
| SEC-S2-5 | pass | `MemoryStore`, `MemOp`, `MemState`, `ItemDetails`, `details`, `lock_default` all `#[cfg(test)]` (:574, :607, :621, :903-1008); DH session only (`EncryptionType::Dh`); no file backend |
| SEC-S2-6 | fail | attributes `service`/`account`, label `vr-ide SSH <kind> <id>` with no host/user/name (:214-221); Locked never read as Absent (:506-537). Fail only for the absent-bus classification (finding 1): Absent is not decided for "no bus" |
| SEC-S2-7 | pass | `set_perms(possessor ALL)` at once, invalidate + unlink on failure (:827-831); delete invalidates then unlinks (:843-849); `_uid_ses.<uid>` → process keyring, create=true; session keyring never created (:739-757) |
| SEC-S2-9 | pass | length-prefixed sha256 over id/host/port/user/auth tag (+identity for passphrase) (:97-131); mismatch deletes and never grants, delete error still refuses (:160-167); malformed length → zero binding → mismatch (:244-257) |
| SEC-S2-10 | pass | D-SSH2-12: id leaves only after a SS delete Ok/not found; Locked/Absent/Timeout stop and keep the rest; keyutils deletes both kinds best effort and keeps every id; None keeps all with no call (:176-204) |
| SEC-S2-29 | pass | no new crate or async runtime (diff touches no manifest); blocking libdbus on one worker, caller deadlines 5+8 s / 30+8 s after `Prompting`, abandoned jobs skipped and abandoned writes/deletes not done (:357-437, :439-504) |
| USER-13 | pass | backend choice, fallback, pending retry and mismatch delete all decided in code |
| USER-21 | pass | tests use `example-host`, `someone`, `id_example`; no real names in either file |

CHANGES_REQUESTED

## Re-check round 1 (commit 8d03d14f, round diff 9c50e15f..8d03d14f)

Finding 1 as filed is fixed. `session_bus_check` (secret_store.rs:575-603) does the same lookup as the crate's `lookup_session_address` (empty counts as unset; the socket must be owned by `getuid()`; it is stricter only for an empty `XDG_RUNTIME_DIR`, which leads to keyutils, a safe result). `DbusService::connect` (:666-668) calls it on the worker before the crate, so with no address and no user socket libdbus never autolaunches, and `Unavailable` → `Absent` → keyutils. `NotSupported` stays out of `ABSENT_NAMES`. The pure tests cover the cases asked for. The two child-process tests are hermetic (`env_clear`, no `DISPLAY`, own `XDG_RUNTIME_DIR`, 60 s kill) and run by default without touching the user's bus. The red proof in the notes fails on the 9c50e15f behaviour.

The declared residual is described too narrowly and is not acceptable as written:

[major] crates/vr-ide/src/ssh_conn/secret_store.rs:591-593, :58-65 — AC-3 / SEC-S2-6: a set but unusable `DBUS_SESSION_BUS_ADDRESS` still never reaches keyutils
Scenario: the check accepts any non-empty address. Containers often set `DBUS_SESSION_BUS_ADDRESS=/dev/null` or `disabled:` to silence D-Bus clients (common in headless-browser images). Run in such a container, vr-ide in TUI mode gets a libdbus error from `Channel::open_private` with no bus contacted. Probed here with `env -i … dbus-send --session`: "Address does not contain a colon" and "Unknown address type", both `org.freedesktop.DBus.Error.BadAddress` in libdbus. With `autolaunch:` and no `DISPLAY`, the error is "Unable to autolaunch … without a $DISPLAY" (`NotSupported`). None of these names is Absent, so `open_with` keeps the Secret Service store and every get/set fails with "keyring error …". This is the round-0 failure in another form: the password can never be kept, and the login-session keyring is never used. The notes say an `autolaunch:` address is "bounded by the deadlines → Timeout". That is true only when `DISPLAY` is set. Without `DISPLAY` it fails at once with `Other`.
Fix: (a) add `org.freedesktop.DBus.Error.BadAddress` to `ABSENT_NAMES`. libdbus raises it only while parsing or opening an address, and a running Secret Service never sends it, so this is no downgrade path. Add a mapping test for it. (b) In `session_bus_check`, treat as `Unavailable` an address whose every `;`-separated entry is `autolaunch:…` while `DISPLAY` is unset or empty. This mirrors libdbus `_dbus_get_autolaunch_address`, which refuses for the same reason. Add pure tests for `/dev/null`, `disabled:` and `autolaunch:` with and without `DISPLAY`, plus one child-process test with `/dev/null`.
Accepted residual (no finding): `autolaunch:` with `DISPLAY` set. `dbus-launch` usually gives a working bus, and when it hangs the hang stays on the worker and the caller is bounded at 5 + 8 s. The UI thread never blocks.

[minor] secret_store.rs:666-667 — the setuid test compares only real and effective IDs. On glibc, the crate's `is_setuid` also checks saved IDs and `AT_SECURE` (bus.rs:235-250). A process with file capabilities passes this check, then the crate calls `new_session()` and libdbus autolaunches. vr-ide is not installed with setuid or file capabilities, so no user can reach this today. Fix: also return `Unavailable` when `getauxval(AT_SECURE) != 0`.

No other new defect found: the round adds no manifest change, and `rustix` with its `process` feature was already a dependency.

## Files read (round 1)
- round diff 9c50e15f..8d03d14f (secret_store.rs, secret_store_tests.rs); secret_store.rs :58-72, :518-539, :640-690, :1046-1047 at 8d03d14f
- dbus-secret-service-4.2.1 src/bus.rs :1-60, :170-220, :235-319
- 04_dev_S2-8.md "Fix round 1"; 01_spec-ssh2.md AC-3; 02_threat-model-ssh2.md SEC-S2-6, SEC-S2-29

## Rule check S2-8
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | fail | unset/empty address with no user socket → keyutils (fixed, tests `no_session_bus_*`); a set but unusable address (`/dev/null`, `disabled:`, `autolaunch:` without DISPLAY) → `Other`, Secret Service store kept, no fallback (round-1 major) |
| AC-11 | pass | round touches no delete/grant/retry code |
| SEC-S2-5 | pass | round adds no backend; `env_of`/child helper are test-only |
| SEC-S2-6 | fail | `NotSupported` correctly kept non-Absent (test `not_supported_from_the_service_is_never_absent`); Absent still not decided for an unusable address (round-1 major) |
| SEC-S2-7 | pass | keyutils code unchanged |
| SEC-S2-9 | pass | binding code unchanged |
| SEC-S2-10 | pass | retry code unchanged |
| SEC-S2-29 | pass | no manifest change; pre-check runs on the worker inside `connect`; the residual autolaunch hang with DISPLAY stays bounded by the caller deadline |
| USER-13 | pass | the no-bus decision is made in code before the client is called |
| USER-21 | pass | tests use temp dirs and `/nonexistent`; no real names |

CHANGES_REQUESTED

## Re-check round 2 (commit 61b350b3, round diff 8d03d14f..61b350b3)

Both round-1 findings are fixed, and the round adds no new defect.

- Major (unusable address), fixed. `org.freedesktop.DBus.Error.BadAddress` is now in `ABSENT_NAMES` (secret_store.rs:58-61). Through the crate's `connect_address`, `/dev/null` and `disabled:` now fail at once and lead to keyutils. The child-process test `a_disabled_bus_address_opens_keyutils_at_once` (with `/dev/null`, no `DISPLAY`) proves this end to end, and it fails on the mutated build (r2-red.log). `BadAddress` comes only from parsing or opening an address, so a running Secret Service cannot use it to cause a downgrade. The `prompting` connection opens only after `quick` has connected with the same environment, so it never reaches this path. `session_bus_check` (:595-607) returns `Unavailable` when every non-empty `;` entry starts with `autolaunch:` and `DISPLAY` is unset or empty. That matches libdbus `_dbus_get_autolaunch_address`, which refuses when `DISPLAY` is NULL or empty. Tests cover no `DISPLAY`, an empty `DISPLAY`, two entries and a separators-only address. With `DISPLAY` set, `autolaunch:` is left to libdbus, which is the residual accepted in round 1. For `unix:path=/dead;autolaunch:`, libdbus returns the first entry's error (`FileNotFound`, which is Absent), so that address also falls back.
- Minor (AT_SECURE), fixed. `is_setuid()` (:619-636) adds `getauxval(AT_SECURE)`, which also covers setgid and file capabilities. The pure seam `secure_exec` is tested for each input. Saved IDs are not compared, but a secure exec of a setuid binary already sets `AT_SECURE`, and vr-ide never calls `setresuid` itself.
- Note, not a finding: `autolaunch:;unix:path=…` with no `DISPLAY` still reaches libdbus. Its first error is `NotSupported` → `Other`. Nobody configures an address like that in practice.
- The round changes no manifest. `libc` was already a dependency (crates/vr-ide/Cargo.toml:43). The notes show fmt, the module's tests (50 passed), clippy and check all green.

## Files read (round 2)
- round diff 8d03d14f..61b350b3 (secret_store.rs, secret_store_tests.rs); 04_dev_S2-8.md "Fix round 2"; crates/vr-ide/Cargo.toml (libc line)

## Rule check S2-8
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | no bus, a dead address, `/dev/null`/`disabled:` (BadAddress → Absent) and `autolaunch:` without DISPLAY (pre-check) all reach keyutils; child tests `no_session_bus_*`, `a_dead_bus_address_*`, `a_disabled_bus_address_opens_keyutils_at_once` |
| AC-11 | pass | delete/grant/retry code unchanged in rounds 1-2 |
| SEC-S2-5 | pass | no backend added; new helpers are test-only or pure |
| SEC-S2-6 | pass | `NotSupported` stays non-Absent (test `not_supported_from_the_service_is_never_absent`); only BadAddress was added, and a running service never sends it; Locked mapping unchanged |
| SEC-S2-7 | pass | keyutils code unchanged |
| SEC-S2-9 | pass | binding code unchanged |
| SEC-S2-10 | pass | retry code unchanged |
| SEC-S2-29 | pass | no manifest/lockfile change; pre-check and `getauxval` run on the worker in `connect`; the accepted autolaunch-with-DISPLAY residual is bounded by the 5 + 8 s caller deadline |
| USER-13 | pass | the no-bus decision is made in code |
| USER-21 | pass | tests use temp dirs, `/nonexistent`, `:0`; no real names |

APPROVED
