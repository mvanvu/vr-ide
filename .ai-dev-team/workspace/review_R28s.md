# Review R28s — vr-config `[remote]` settings (commit 3280c5e, worktree r28a)

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.
Skills: code-review-checklist, security-review-checklist (SEC-R1).
Ran: `run-heavy.sh cargo test -p vr-config remote` -> 5 passed. Red logs in qa-artifacts/R28s/ show the refused-values test failing on both mutations.

## Files read
- crates/vr-config/defaults/settings.toml — read
- crates/vr-config/src/settings.rs — read (diff, plus `load`, `parse`, `save_value`)
- crates/vr-config/src/lib.rs — read
- Followed: crates/vr-remote/src/ssh/scripts.rs:96-100 (`arg_ok`), :180-245 (`InstallDir`); crates/vr-ide/src/config_reload.rs:108-160; crates/vr-ide/src/i18n/mod.rs:140-175

## Equivalence with `InstallDir::parse` (checked by hand)
Both functions use the same prefix split, the same trailing-`/` trim, the same root list (equal or `r/` prefix on the trimmed path), the same charset and the same part rule. The only difference is length. vr-config allows `dir.len() <= 200` on the raw value. vr-remote checks `arg_ok("home:"+rel | "abs:"+full) <= 256` after the trim. So every value vr-config accepts is also accepted by parse. Parse alone also accepts 201 to about 252 bytes, and long runs of trailing slashes. That gap fails closed. Newline, NUL, unicode look-alikes, `$`, `;`, backtick, space, `~user/`, relative paths, `..`, `.` and empty parts are refused by both (ASCII-only charset, prefix rule). The warning never echoes the value: `parse` returns the fixed `INSTALL_DIR_RULE`, and the key is `remote`. `helper_download` is a bool that defaults to true. `deny_unknown_fields` is set on the table. The reload path runs the same `Settings::load`, so the validation is the same there.

## Findings

[major] crates/vr-config/src/settings.rs:218-236 (with :127) — `[remote]` is accepted or rejected as one block, so `helper_download = false` is silently turned back on
Scenario: the user file contains `[remote]\nhelper_download = false\ninstall_dir = "/tmp/vr"`, or a typo such as `instal_dir = "~/x"`. `load` tries the top-level key `remote` as a whole. `parse` fails, the whole user table is dropped, and the default `helper_download = true` comes back. The user explicitly turned off the network download, and the helper is downloaded anyway. The warning names only install_dir or the unknown field. It never says the download setting was also dropped. The other way round has the same problem: a valid `install_dir = "/srv/me/vr"` with a typo in `helper_downlod` puts the helper in `~/.vr-ide-server`, a folder the user did not choose.
Fix: in `load`, merge the `remote` table one sub-key at a time, the way top-level keys are merged: start from the merged default table and insert and `parse` each sub-key alone. An unknown sub-key then gives `UnknownSetting { key: "remote.<k>" }` and only that sub-key is dropped. Add tests for: a bad `install_dir` with `helper_download = false` keeps false; a typo key next to a valid `install_dir` keeps the dir.

[major] crates/vr-config/src/settings.rs:155-188 — BASE-16: the SEC-R1 install-dir rule is written twice (vr-remote scripts.rs:190, 198-228)
Scenario: today the two copies agree, apart from the length gap above, which fails closed. A later change to one copy is not caught by any test, for example adding `/var/crash` or `/run/lock` (both world-writable sticky directories that both copies accept today), or allowing `+`. vr-config then shows no warning for a folder that connect refuses, or the other way round. This is validation that must stay in one place.
Fix (in order of preference):
- (a) Move `REFUSED_ROOTS` and a `fn install_dir_parts(&str) -> Option<(bool /*home*/, &str /*rest*/)>` into vr-core (no dependencies). Make `vr-config` depend on vr-core. Both `valid_install_dir` and `InstallDir::parse` call it, and only the 200-byte cap stays in vr-config.
- (b) Make `InstallDir::parse` call `vr_config::valid_install_dir` (vr-config depends only on serde and toml).
- (c) At minimum, add a vr-ide test (vr-ide depends on both crates) that runs a list of accepted and refused values, including the 200/201 boundary, through both functions and asserts they agree for every value of 200 bytes or less.

[minor] crates/vr-config/src/settings.rs:780-800 — refused cases from the brief are not tested
The behavior is correct (the charset is ASCII-only), but no test pins `"~/a\nb"`, `"~/a\0b"`, `"~root/x"`, `"~/a$(id)"`, `` "~/a`b" ``, a fullwidth `"~/a／b"`, or `"/run/user/"` with a trailing slash. Fix: add them to the `bad` list.

[minor] .ai-dev-team/workspace/04_dev_R28s.md (Rule compliance) — AC-R4 is claimed for "default kept on a bad value"
In 01_spec-remote.md:113, AC-R4 is the rule for servers that are not Linux x86_64/aarch64. It does not apply to this task. Fix: change it to n-o and cite the rule the developer meant.

Note for R28d (not this diff): `config_reload.rs:131-150` copies only `Settings::names()` and `ai_tools`. A valid `[remote]` edit made while the app runs is validated but never applied, and saving reports "unchanged". R28d must add an `old.remote != file.remote` branch.

## Rule check R28s
| Rule | Status | Evidence |
|---|---|---|
| BASE (scope) | pass | the commit touches only the 3 listed vr-config files; the red-proof mutation was restored (`cmp` in the notes) |
| BASE-16 | fail | the install-dir rules are copied from vr-remote InstallDir::parse (finding 2) |
| BASE-50 | pass | the reviewer added no files to the project tree; the developer's scratch files are in qa-artifacts only |
| COST | pass | heavy commands ran through run-heavy.sh (notes); the targeted test here also ran through the wrapper |
| SEC-R1 (setting) | pass | charset, `..` rule, refused roots, fixed message, default kept (settings.rs:155-188, 494-496); tests and 2 red proofs |
| AC-R4 | n-o | not this task's concern (see the minor finding) |

CHANGES_REQUESTED

## Round 1 re-check
Diff read: `git diff 3280c5e` in the r28a worktree, which covers crates/vr-config/src/settings.rs, crates/vr-ide/src/lib.rs (the mod line), the new crates/vr-ide/src/remote_setting_tests.rs and crates/vr-remote/src/ssh/scripts.rs (a comment only). All of them read.
Ran through run-heavy.sh: `cargo test -p vr-config remote` -> 9 passed. `cargo test -p vr-ide --lib remote_setting_tests` -> 2 passed.

- Finding 1, fixed. `apply_remote` (settings.rs:487-516) inserts and parses each sub-key alone on top of the merged table. A bad value gives `InvalidValue` for `remote.<k>`, and only that key keeps its default. An unknown sub-key gives `UnknownSetting` with `remote.<k>`, which uses the normal wording. A `remote` that is not a table goes through `parse`, which always fails for a non-table, so it warns and `merged` is untouched. The four new tests cover: a bad dir with download=false, a typo next to a valid dir, a wrong type in one key, and a non-table `remote`. The fixed message for install_dir is unchanged, so the value is still never echoed.
- Finding 2, fixed as option (c). The test calls `vr_config::valid_install_dir` and `vr_remote::ssh::InstallDir::parse` on the same list (edge cases, lengths 197-257). It asserts both give the same answer up to 200 bytes and that the setting refuses everything above 200. It fails if either copy changes its answer for any listed value (prefix, `.`/`..`/empty parts, one of the 4 roots, the listed metacharacters, the caps).
- Finding 3, fixed. Newline, NUL, `~root/x`, `$(id)`, backtick, fullwidth slash and `/run/user/` are in the refused list and also in the agreement list.
- Finding 4: corrected by the leader.

[minor] crates/vr-ide/src/remote_setting_tests.rs:7-50 — the agreement test only checks the values on its list, so some drift still passes
Scenario: if a fifth refused root (for example `/run/lock`) is added to only one copy, the test still passes because no listed value is under it. The same happens if one copy starts allowing an extra byte such as `+` or `:`. Both cases fail closed at connect (parse is the gate), so a user sees at most a connect refusal with no settings warning.
Fix (cheap): loop over all 256 byte values `b` and compare both functions on `~/a{b}c` and `/opt/a{b}c`. Make both root lists `pub` and assert they are equal, then test `r`, `r/` and `r/x` for every root `r`.

[minor] crates/vr-config/src/settings.rs:496 — the known sub-key names are hard-coded (`"install_dir" | "helper_download"`)
Scenario: if a field is added to `RemoteSettings` and to the defaults but not to this list, a user's value for it is reported as unknown and dropped.
Fix: use `merged["remote"].as_table().is_some_and(|t| t.contains_key(&k))`. The default table always holds every field.

No new blocker or major issue.

## Rule check R28s (round 1)
| Rule | Status | Evidence |
|---|---|---|
| BASE (scope) | pass | vr-config, vr-ide (test plus mod line) and vr-remote (comment only), as the fix needed |
| BASE-16 | pass | the duplicated rule is now guarded by remote_setting_tests.rs; the minor finding above notes what it does not cover |
| BASE-50 | pass | the reviewer added no files to the project tree |
| COST | pass | targeted tests through run-heavy.sh |
| SEC-R1 (setting) | pass | same rule, now applied per key; fixed message; default kept |
| AC-R4 | n-o | not this task's concern |

APPROVED
