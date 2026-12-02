# R28s vr-config [remote] settings (finish)
Worktree .claude/worktrees/r28a (branch r28a-task, base e4161b7). Side fe. Files: crates/vr-config/{defaults/settings.toml,src/settings.rs,src/lib.rs}. No vr-ide file touched.

## Review of the existing edits
- `valid_install_dir` matches vr-remote `InstallDir::parse` (crates/vr-remote/src/ssh/scripts.rs:198-228): `~/<rel>` or `/<abs>`, charset `[A-Za-z0-9._/-]`, no empty/`.`/`..` part, trailing `/` ignored, refused roots /tmp /var/tmp /dev/shm /run/user (equal or below), plus the 200-byte cap. vr-remote additionally limits the script arg to ARG_MAX; 200 < that, so vr-config is never looser.
- Bad value: parse() returns fixed `INSTALL_DIR_RULE` (no value echoed), the file's value is dropped and the default stays (test asserts the message equals the constant and the default is kept). `helper_download` bool default true; `deny_unknown_fields` on the table.
- Roots are checked before the `..` check on the raw string, so `/opt/../tmp/x` is refused by the `..` rule and `//tmp/x` by the empty-part rule (both tested).

## Changes this round
- settings.rs tests: added refused `/run/user`, `/tmp/`, `//tmp/x`, `/opt/../tmp/x`; added the 200-byte boundary (200 accepted, 201+ refused). rustfmt run on settings.rs only.

## Red proof (qa-artifacts/R28s/, original at settings.rs.orig)
1. Mutation: roots check `full == *r || ...` -> `full == *r && false && ...` (accepts /tmp). Result (red1.log): `remote_install_dir_refused_values_keep_the_default ... FAILED`, panic `"/tmp/x" must be refused`; 4 others ok. Restored with cp, `cmp` -> identical.
2. Mutation: `dir.len() <= INSTALL_DIR_MAX` -> `<= usize::MAX`. Result (red2.log): same test FAILED. Restored with cp, `cmp` -> identical.

## Commands
- `cargo test -p vr-config` -> 32 passed, 29 passed, 8 passed, 0 failed (after restore).
- `cargo check -p vr-ide` -> Finished, no errors, vr-ide unedited.
- Guard: `$TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` -> clean (Finished, exit 0). (First attempt failed fmt on two spots in my file; fixed with rustfmt, rerun green.)

## Rule compliance
| Rule | Status | Evidence |
| BASE | pass | scope = 3 vr-config files |
| COST | pass | heavy via run-heavy.sh, nothing left running |
| SEC-R1 (setting) | pass | refused list incl. /tmp/x, ~/a/../b, ~/a;b, /run/user/1/x; value never echoed; default kept. The vr-ide re-check before spawn is vr-ide's, not this task |
| AC-R4 | n-o | AC-R4 covers non-Linux-x86_64/aarch64 servers; not exercised by this task (corrected by the leader after review R28s) |
| BASE-54 | pass | scratch only in qa-artifacts/R28s/ |
Counts: pass 5, n-a 0.

## Fix round 1
- Finding 1: `Settings::load` now applies a user `[remote]` table key by key (`apply_remote` in settings.rs). A bad value warns `InvalidValue` keyed `remote.install_dir`/`remote.helper_download`; an unknown sub-key warns the normal `UnknownSetting` naming `remote.<key>` (QC addendum); a non-table `remote` warns and keeps defaults. Red first: 3 new tests in `remote_keys_tests` failed before the change (bad install_dir + helper_download=false, typo key + valid install_dir, wrong type in one key), green after; the unknown-key test asserts `UnknownSetting` key `remote.instal`.
- Finding 2 (D98): crates/vr-ide/src/remote_setting_tests.rs (+ `mod` line in lib.rs) asserts `valid_install_dir` == `InstallDir::parse(..).is_ok()` over the old cases, the edge cases and lengths 197..257 (above 200 the setting must refuse; documented, fails closed), plus a test of the intended 200/256 difference. Comment in each copy names the other (vr-remote: comment only).
- Finding 3: refused list now also has `~/$(id)`, backtick, newline, NUL, `~root/x`, fullwidth slash, `/run/user/`.
- Finding 4: AC-R4 is n-o for this task (table in the first section: read AC-R4 as n-a).
- Commands: `cargo test -p vr-config` -> 36, 29, 8 passed, 0 failed. `cargo test -p vr-ide --lib remote_setting_tests` -> 2 passed. Guard `$TEAM_BIN/run-heavy.sh bash -c 'cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings'` -> clean.
- Rule compliance (round 1): BASE pass, COST pass, SEC-R1 pass, BASE-16 pass, BASE-54 pass, AC-R4 n-a.
