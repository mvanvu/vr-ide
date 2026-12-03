# PK4 An open window after an upgrade: say "restart", not "reinstall"
Worktree: .claude/worktrees/pk4 (branch team/pk4 from master 1cc5cd3). Mode: implement (bug), side be. Not committed (leader commits).

## Progress
- read: PK1 notes, crates/vr-remote/src/{builds.rs,error.rs,supervisor.rs,ssh/install.rs}, crates/vr-remote/build.rs (hashes compiled in), crates/vr-ide/src/remote/connect.rs (error_text, HelperSource), crates/vr-ide/src/reload.rs (strip_deleted, /reload), i18n en/vi, scripts/install.sh (default root ~/.cargo, never sudo)
- code: error.rs (2 variants), builds.rs (probe + packaged_mismatch + Table injection), supervisor.rs (lasting), connect.rs + en/vi (2 keys), main.rs (capture at start); tests written (no cargo test, USER-20); rustfmt on changed files
- check: one queued `cargo check --workspace --all-targets` → exit 0, 0 warnings (log qa-artifacts/PK4/check.log)
- capabilities.md line added (PK4)

## Cause
crates/vr-remote/build.rs compiles the helpers' sha256/size into the binary. `apt upgrade` renames a new /usr/bin/vr-ide and new /usr/share/vr-ide/server/*/vr-server over the old files; an open window keeps running the old binary with the OLD hashes. `builds::lookup` then finds the packaged helper (first candidate), it does not match, and a packaged mismatch always returned `HelperFileMismatch` → "packaging error: reinstall with scripts/install.sh" — wrong for a package install (and that advice installs a second copy under ~/.cargo).

## Fix
- `crates/vr-remote/src/builds.rs`:
  - `note_exe_at_start()` records the running binary's file (`ExeStamp{dev, ino, size, mtime, mtime_nsec}` of `current_exe` without ` (deleted)`) in a `OnceLock`; `crates/vr-ide/src/main.rs` calls it once, after the helper/CLI forms and before the editor starts (the detached window child and a /reload's new process each capture their own).
  - `exe_replaced()`: true when `current_exe()` (readlink of /proc/self/exe) ends with ` (deleted)` (what a dpkg rename-over leaves), or when the file at the path now has another stamp than at start. No capture or no stat now → false (no evidence: the old refusal stands).
  - `packaged_mismatch(table, opts)` decides the refusal for a packaged mismatch only: `exe_replaced` → `ExeReplaced`; else exe folder == `<SYSTEM_PREFIX>/bin` (`/usr/bin`) → `PackageHelperMismatch`; else `HelperFileMismatch` (unchanged text). The probe is asked only on that path (cost: one readlink + one stat, only on a refusal).
  - Test seam: `Table` gains `system_prefix` and `exe_replaced: &dyn Fn() -> bool` (`helper_for` passes `/usr` and the real probe).
- `crates/vr-remote/src/error.rs`: `ConnectError::ExeReplaced` ("vr-ide was updated on disk after it started: restart vr-ide to connect (/reload reopens your files and terminals)"), `ConnectError::PackageHelperMismatch` ("… in the vr-ide package (/usr/share/vr-ide/server) … reinstall the package with sudo apt install --reinstall vr-ide"); Debug arms.
- `crates/vr-remote/src/supervisor.rs`: both new variants are lasting (`Next::Fail`), like `HelperFileMismatch` — a retry cannot help until restart/reinstall.
- `crates/vr-ide/src/remote/connect.rs` `error_text` + `crates/vr-ide/src/i18n/{en,vi}.toml`: keys `rconnect.err_exe_replaced`, `rconnect.err_package_helper_mismatch`.

Installation-aware advice — chosen: done, by the exe folder. `/usr/bin` (where the deb puts it; scripts/install.sh never uses sudo and defaults to ~/.cargo) → apt reinstall advice; any other folder (cargo/scripts install, `<root>/bin`, or `server/` beside the binary) → the existing scripts/install.sh text. An install that replaced the binary (deb, or scripts/install.sh rebuilding ~/.cargo/bin/vr-ide) gets the restart message in either case.

Unchanged when the binary was not replaced: lookup order, accept/skip rules, dev dist/cache skipping, downloads, and the `HelperFileMismatch` text for non-/usr/bin installs (`ssh/install.rs:385`'s internal sanity check also keeps `HelperFileMismatch`).

## Tests (written; run at the gate — USER-20 allows no cargo test here)
## Tests for the gate
| Test | Proves | Fails on the old code because |
|---|---|---|
| builds.rs `a_replaced_app_binary_turns_a_packaged_mismatch_into_restart` | mismatching share/ and beside-the-binary helper + injected probe "replaced" → `ExeReplaced`, also when the exe folder is the system bin; text says "restart vr-ide", no "install" | old lookup returns `HelperFileMismatch` (and the variant/seam did not exist: compile error) |
| builds.rs `a_packaged_mismatch_without_a_replaced_binary_keeps_its_refusal` | probe "not replaced" → `HelperFileMismatch` (text keeps scripts/install.sh), probe asked once; exe in `<prefix>/bin` → `PackageHelperMismatch` with `sudo apt install --reinstall vr-ide`, no scripts/install.sh | old code returns `HelperFileMismatch` for the system bin |
| builds.rs `the_replaced_probe_is_asked_only_for_a_packaged_mismatch` | with the probe saying "replaced": a matching packaged file is still used, stale dev dist/ and cache still skipped (DownloadOff / NoHelperBuild), probe never asked | guards "no behaviour change" (new behaviour) |
| builds.rs `replaced_reads_the_deleted_mark_and_the_file_identity` | ` (deleted)` mark → true; any of dev/ino/size/mtime/mtime_nsec differing → true; no capture or no stat → false | new function |
| builds.rs `a_file_renamed_over_the_path_has_another_stamp` | a dpkg-style write-beside + rename over the path changes the stamp (same bytes), a missing path has no stamp | new function |
| builds.rs `the_running_test_binary_is_not_reported_replaced` | real probe in a real process: capture works, an untouched binary is not "replaced" | new function |
| remote_connect_wiring_tests.rs `remote_connect_wiring_helper_mismatch_texts_say_restart_or_how_to_reinstall` | en+vi: restart text names restart and /reload, no "install"; package text has the apt command, no scripts/install.sh; the old mismatch text keeps scripts/install.sh | keys did not exist |
| remote_connect_wiring_tests.rs `remote_connect_wiring_every_connect_error_has_a_catalog_text` (extended) | both new variants have en and a different vi catalog text | — |
Existing builds.rs tests (`tampered_or_truncated_file_beside_the_app_refuses`, `non_regular_candidate_refuses_without_blocking`, `symlinked_candidate_is_judged_by_its_content`) keep expecting `HelperFileMismatch` (fixture: probe false, prefix elsewhere) — they prove the genuine-mismatch path is unchanged.
Gate command (related): `cargo test -p vr-remote --lib builds::` and `cargo test -p vr-ide --lib remote_connect_wiring_` (through run-heavy.sh). Flake risk: `the_running_test_binary_is_not_reported_replaced` would fail if another agent rebuilds this very test binary in the shared target dir while it runs (it then really was replaced).

## Commands run + result
```
rustfmt --edition 2024 crates/vr-remote/src/{builds,error,supervisor}.rs crates/vr-ide/src/{remote/connect,remote_connect_wiring_tests,main}.rs   → clean
$TEAM_BIN/run-heavy.sh cargo check --workspace --all-targets   (CARGO_TARGET_DIR=qa-artifacts/gate1/target)
    Checking vr-remote / vr-server / vr-ide ...
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 45.24s
exit=0   (0 warnings; log qa-artifacts/PK4/check.log)
```
`git diff --stat`: en.toml +2, vi.toml +2, main.rs +3, remote/connect.rs +2, remote_connect_wiring_tests.rs +27, builds.rs +253/-2, error.rs +17, supervisor.rs +2.

## Files changed (repo-relative)
- crates/vr-remote/src/builds.rs, crates/vr-remote/src/error.rs, crates/vr-remote/src/supervisor.rs
- crates/vr-ide/src/main.rs, crates/vr-ide/src/remote/connect.rs, crates/vr-ide/src/remote_connect_wiring_tests.rs
- crates/vr-ide/src/i18n/en.toml, crates/vr-ide/src/i18n/vi.toml
- Team files: $TEAM_WS/04_dev_PK4.md, $TEAM_STATE/capabilities.md (one line), $TEAM_WS/qa-artifacts/PK4/check.log

## Deviations from the plan
- None in behaviour. Two variants instead of one (restart + package-aware reinstall), as the brief allowed "if cheap".

## Out-of-scope issues noticed
- A replaced binary could still connect if the old helper were reachable (e.g. a cached download for a release manifest): not attempted; the brief asks for the restart message, and the new binary needs a restart anyway.
- packaging/deb/postinst's "restart open windows" note (PK1) stays useful; the app now says it on connect too.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| strip ` (deleted)` from current_exe | `grep -rn current_exe crates`, crates/vr-ide/src/reload.rs `strip_deleted` | same 4-line logic re-written in vr-remote: vr-remote cannot depend on vr-ide (reverse dependency) |
| exe-replaced probe | capabilities.md (`grep -i deleted\|replaced\|exe`) | nothing; built `note_exe_at_start`/`exe_replaced`, indexed in capabilities.md |
| restart wording | /reload catalog text (en.toml "reload") | message points at the existing /reload |
| lookup test fixture | builds.rs `Fixture` | extended (probe, call counter, system-prefix switch) |

## Self-review
- Diff touches only the brief's files (+ supervisor.rs exhaustive match, main.rs capture call, wiring test).
- Probe runs only on a packaged mismatch; no I/O added on the success path. Capture is one stat at start.
- No new state beyond a write-once OnceLock; no threads.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-11 | pass | nothing staged or committed; `git status` in the worktree shows only modified files |
| BASE-24 | pass | no merge in this task; nothing staged |
| BASE-16 | pass | `## Reuse` table; capabilities.md PK4 line added |
| COST-8 | pass | edits with Edit/Write only; no heredoc/sed -i; rustfmt only on the 6 changed .rs files |
| USER-20 "Rust builds never run in parallel and never per task." | pass | amended rule: one queued `cargo check --workspace --all-targets` through run-heavy, no tests — exactly one such run (exit 0); no cargo test, build or clippy |

Brief's CLAUDE.md / task rules (no rule IDs):
- Code decides: pass — `builds::packaged_mismatch` detects the replaced binary (`exe_replaced`) and the install kind (`/usr/bin`) in code; the user only gets the one action (restart or apt reinstall), no postinst note to read.
- i18n en+vi: pass — en.toml/vi.toml `rconnect.err_exe_replaced`, `rconnect.err_package_helper_mismatch`; wiring tests check both languages.
- No behaviour change when the binary was not replaced: pass — probe false → same `HelperFileMismatch` (existing tests unchanged); `the_replaced_probe_is_asked_only_for_a_packaged_mismatch`. Only exception, asked by the brief: a genuine mismatch for an exe in /usr/bin now gives apt advice.
