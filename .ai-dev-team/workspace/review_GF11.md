# Review GF11 (commit b707493) — APPROVED

Tools available: Read, Bash (read-only), Write, Skill, SendMessage, SubagentHandback.

## Findings
- [minor] crates/vr-remote/tests/reconnect.rs:249 (and the spawn_pty Shell opens at :812 and :1000) — in-process server built from ServeOptions with no shell_home: a login shell runs with the real HOME, so `cargo test -p vr-remote` still starts the account's profile files. Not part of the vr-ide lib gate. Fix: `shell_home: Some(<tempdir kept alive for the test>)` (vr-remote has tempfile and testkit in its tests). Recommend doing it in this batch (one line plus keeping the tempdir alive).
- [nit] crates/vr-server/tests/pty.rs: the developer's out-of-scope note is wrong. It starts the vr-server binary with `.env("HOME", <tmp>/home)` (line 128), so it does not leak. No change needed.
- [nit] crates/vr-server/src/dispatch.rs:76 — `Ctx::shell_home()` and the field are not cfg(feature = "testkit") gated; they are always None without it (conn.rs passes `None`), so behaviour is identical. Acceptable.
- [nit] 18 `in_clean_home` wrappers are redundant; remove after gate rerun 3 shows 0.

## Checks
- No production change: `ServeOptions.shell_home` is `#[cfg(feature = "testkit")]`; the release path passes `None` and `launch` falls to `_ => env`. `testkit` is only enabled by vr-remote's testkit feature and dev-dependencies (vr-remote, vr-ide), same as the existing `fs_prefix`; resolver 3 does not unify dev-dep features into non-test builds; vr-server's [features] comment says never in the musl release; vr-remote build.rs does not enable it. `cfg!(test)` in `spawn_here` is false in the binary and in integration tests.
- Correctness: `in_home` is applied after `child_env`, so a client-sent HOME cannot override it; HOME is replaced once; ENV/BASH_ENV/ZDOTDIR are dropped; agents are untouched. `remote_at_in_process_home` panics for an unset HOME or one equal to the passwd home (canonicalized); with no passwd entry it only needs HOME set. remote_guard still reads home/.profile through the process HOME.
- Home removal: `ShellHome::drop` runs synchronously when the handle is dropped (after `gate.kill`). A shell still running finds a missing dir and cannot recreate it. A race with `remove_dir_all` at worst leaves an empty temp folder (cosmetic).
- USER-4: pass — only repo files are changed; nothing in the user's own files is read or written.
- Tests: the /proc/<pid>/environ read shows the exec-time environment, so it does not depend on timing (it needs same-uid access, which holds). The `echo` wait is only a "shell is up" gate. The pty test's `drop(h)` then `!home.exists()` is deterministic because removal is synchronous in Drop. The unit test for `in_home` is pure.
- BASE-16: `parse_passwd` is reused, `fs_prefix` precedent followed. `started_with` is duplicated in two crates' tests (minor, noted).
- COST-31: self-review present and sane. Evidence: cargo check exit 0 plus rustfmt; tests not run (USER-20), left to the gate.

## Files read
All 8 files of the diff: read.

## Rule check GF11
| Rule | Result |
|---|---|
| BASE-2 | pass (testkit-only field, `..default()` literals) |
| BASE-3 | pass (3 tests; red not run per USER-20) |
| BASE-4 | pass (check and fmt in notes) |
| BASE-9 | pass (0700 create, no reuse, opt-out guard) |
| BASE-16 | pass (capability line and Reuse table) |
| BASE-22 | pass (follows the fs_prefix pattern) |
| BASE-23 | pass (all server shell paths go through `launch`) |
| COST-31 | pass |
| USER-4 | pass |
| USER-20 | pass (one cargo check, no tests) |

Verdict: APPROVED
