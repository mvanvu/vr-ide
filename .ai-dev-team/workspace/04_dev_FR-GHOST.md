# FR-GHOST — vr-remote MasterConfig reads ssh's own target names

Worktree: .worktrees/fr-ghost (branch team/fr-ghost, base 910949e7). Side: be. Decision: D-SSH2-18.

## What changed
- `crates/vr-remote/src/ssh/master.rs`
  - `MasterConfig.names: Result<SshNames, SshNamesError>` — new field, parsed in `parse_master_config` from the same `ssh -G -N` output (no second ssh run).
  - `pub struct SshNames { user: String, hostname: String, host_key_alias: Option<String>, port: u16 }` — the S2-9b `GHost` maps 1:1 onto it.
  - `pub enum SshNamesError { Missing(&'static str), Malformed(&'static str) }` — carries the ssh -G key (`user`, `hostname`, `hostkeyalias`, `port`).
  - Rules: keys case-blind (like the other keys); value must be exactly one word; key printed twice → Malformed; `port` must be plain ASCII digits in 1..=65535 (no sign, prefix, trailing text; `u16::from_str` alone would accept `+22`); `hostkeyalias none` (any case) or absent → `None`; Malformed wins over Missing so the error names the broken line. Nothing defaults (no port 22, no local user).
  - `master_config` does not fail on a names error: the caller (S2-9b / S2-10b) decides; the other settings still parse.
- `crates/vr-remote/tests/master.rs` — imports + 3 tests:
  - `master_config_reads_ssh_s_own_target_names_from_the_same_read`
  - `master_config_names_are_never_guessed_when_missing_or_malformed`
  - `master_config_carries_the_names_from_the_one_ssh_g_run` (Rig: one `-G` call, names reach `ControlMaster::config()`).

## Construction sites
Only one: the struct literal inside `parse_master_config` (grep `MasterConfig {` over crates/ and vr-ide/). No other site needed changes; vr-ide/src/ssh_conn/* untouched.

## Red proof
Base master.rs (git show HEAD) + new tests: `cargo test -p vr-remote --test master --no-run` → 5 errors (unresolved `SshNames`/`SshNamesError`, no field `names`). Log: qa-artifacts/FR-GHOST/red.log. File restored from backup and cmp'd.

## Status
- `cargo test -p vr-remote --lib --test master --no-fail-fast`: lib 107 passed, master 30 passed (3 new). Log test2.log.
- `cargo test -p vr-remote master` (filter) stops at e2e_sshd: not-run — no built musl helper `dist/server/x86_64-unknown-linux-musl/vr-server` in the fresh worktree (scripts/build-server.sh); unrelated to this change, covered at merge. Log test.log.
- `cargo check --workspace --all-targets` 0; `cargo clippy --workspace --all-targets -D warnings` 0; rustfmt --edition 2024 --check on both changed files 0.
- Red-proof backup qa-artifacts/FR-GHOST/backup/master.rs cmp-equal to the final file; no experiment left in the tree.

## Left
- (none once green) S2-10b wires `names` into `GHost`.

## Fix round 1
Worktree .worktrees/fr-ghost at 9486ba73. Findings: QC FR-GHOST (9486ba73) in 05_qc_report.md.

### Plan
- `crates/vr-remote/src/ssh/master.rs`: `NamesReader::read` rejects (Malformed(key)) a `user`, `hostname` or `hostkeyalias` value holding any control (C0, DEL, C1 via `char::is_control`), BIDI (U+061C, U+200E/F, U+202A-202E, U+2066-2069), invisible-format (U+200B-200D, U+2060-2064, U+FEFF) or U+FFFD (invalid UTF-8 replaced by the lossy decode: not ssh's real name) character, or starting with `-` (argv-option shape for the `ssh-keygen -R` hint).
- Port `0022` (QC finding 2b): keep — ssh -G prints the port with `%d`, so the number is the same; no ambiguity.

### Failure cases
- C0 / ESC sequence / NUL / DEL / C1 in each of user, hostname, hostkeyalias → test tests/master.rs::master_config_names_refuse_control_bidi_and_invisible_characters
- BIDI U+202A-202E, U+2066-2069, U+061C, U+200E/F in each key → same test
- invisible format U+200B-200D, U+2060, U+FEFF, U+FFFD in each key → same test
- leading `-` in each key → tests/master.rs::master_config_names_refuse_a_leading_dash
- over-rejection: plain names with `-`, `.`, `_`, digits, non-ASCII letters still Ok → tests/master.rs::master_config_names_refuse_a_leading_dash (positive half)
- whitespace-class controls (TAB, VT, FF, CR, NEL, U+2028) already split the value into words → Malformed; covered in the first test's list

### Reuse
| Needed | Looked in | Result |
|---|---|---|
| reject predicate for control/BIDI/format chars | capabilities.md, `grep -rn 'is_control\|202e\|bidi' crates` | vr-git `sanitize_line`, vr-remote `error.rs` sanitize, vr-ide `safe_text::is_unsafe_char` are display filters (make visible, keep TAB, no U+200B-D/FEFF); vr-ide not a dependency of vr-remote. New private `plain_name` in master.rs |

### Progress
- Tests written first (tests/master.rs), run on unchanged 9486ba73 master.rs: both new tests FAILED for the right reason (`user "a\0b"` and `user "-oProxyCommand=x"` returned Ok). Log qa-artifacts/FR-GHOST/r1-red.log. No mutation experiment was needed (red came from test-first); backup qa-artifacts/FR-GHOST/backup/master.rs.r1-base is the pre-fix copy only.
- First green run found one more gap: `user \u{85}ab` read as `ab` — Rust's `split_whitespace` trims Unicode whitespace (NEL, NBSP, U+2028, U+3000) that ssh keeps as part of its value, so a different name than ssh's was taken. Root cause: words split with Unicode whitespace while ssh splits on ASCII ` `, `\t`, `\r` only. Fix: the names read the rest of the line after the key (`after_key`), trimmed of ssh's own separators only; any whitespace left → Malformed.
- Final: fmt 0, tests green, check 0, clippy 0 (below).

### Change (round 1)
- `crates/vr-remote/src/ssh/master.rs`: `SSH_SPACE` (`' '`, `\t`, `\r`), `after_key(line)`, `one_word(&str)` (non-empty, no whitespace of any kind), `plain_name(v)` (no `char::is_control` = C0/DEL/C1; no U+061C, U+200B-200F, U+202A-202E, U+2060-2069, U+FEFF, U+FFFD; no leading `-`). `NamesReader::read(key, rest: &str)` applies `one_word`, then `plain_name` for user/hostname/hostkeyalias (port keeps `port_number`). `SshNamesError::Malformed` doc lists the new reasons. Public API unchanged.
- `crates/vr-remote/tests/master.rs`: helper `names_with(key, value)`, `NAME_KEYS`; tests `master_config_names_refuse_control_bidi_and_invisible_characters` (each class at start / middle / end of each of the three keys: C0 incl. NUL, BEL, BS, ESC, CSI and OSC 52 sequences, US; DEL; C1 U+0080/0085/009B/009F; BIDI U+202A-202E, U+2066-2069, U+061C; format U+200B-200F, U+2060, U+2064, U+FEFF; non-ASCII whitespace VT, FF, NBSP, U+2028/2029, U+3000; ssh's separators inside the value; ssh's separators around the value still Ok; raw byte 0xFF → U+FFFD → Malformed) and `master_config_names_refuse_a_leading_dash` (`-oProxyCommand=x`, `-`, `--`, `-R` on each key; plain names with dashes/dots/digits and non-ASCII letters stay Ok).
- `.ai-dev-team/capabilities.md` line for master.rs: `MasterConfig.names` / `SshNames` / `SshNamesError` and the name rules.

### Replies to findings
- Finding 1 [major] control/BIDI/format characters accepted: fixed (plain_name + after_key; tests above).
- Finding 2a [minor] hostname with leading `-`: fixed for all three names (a host, login or alias never starts with `-`; it is the shape of an option in the `ssh-keygen -R` hint).
- Finding 2b [minor] port `0022` read as 22: disagree — ssh -G prints the port with `%d`, so the number is the same one ssh uses; no other reading exists.

### Commands (final, worktree .worktrees/fr-ghost, CARGO_TARGET_DIR=qa-artifacts/FR-GHOST/target, CARGO_PROFILE_DEV_DEBUG=0, via run-heavy)
```
rustfmt --edition 2024 --check crates/vr-remote/src/ssh/master.rs crates/vr-remote/tests/master.rs   -> 0
cargo test -p vr-remote --lib --test master --no-fail-fast   -> lib: 107 passed; master: 32 passed (2 new)   (r1-test.log)
cargo check -p vr-remote --all-targets                       -> 0 (r1-check.log)
cargo clippy -p vr-remote --all-targets -- -D warnings       -> 0 (r1-clippy.log)
```
Not run: remote_guard (merge, D173); e2e_sshd (needs the musl helper build; unrelated, merge).

### Self-review
- Names read from the rest of the line after the key, so no Unicode whitespace is silently trimmed; ssh's own separators still are (CRLF, tab-padded lines Ok).
- `hostkeyalias none` check runs after the filter; `none` passes the filter, so `None` is unchanged.
- Port path unchanged except it now also uses the rest of the line (`port 22 23` still Malformed).
- No new state, thread or cached value (no `## New states` needed).

## Threat-model requirements
| Requirement | Result | Evidence |
|---|---|---|
| SEC-S2-17 | pass | names with C0/ESC/C1/BIDI/format chars → Malformed; test master_config_names_refuse_control_bidi_and_invisible_characters |
| SEC-S2-18 | pass | same names feed the ssh-keygen hint; leading `-` and controls refused; tests above |

## Rule compliance
| Rule | Result | Evidence |
|---|---|---|
| BASE-16 | pass | Reuse table: display sanitizers looked at, not reject predicates; capabilities.md line updated |
| USER-21 "never name the user's other projects, customers, hosts" | pass | test names only example.org / generic words |
| BASE-3 | pass | new tests red on 9486ba73 for the right reason (r1-red.log) |
| BASE-6 | pass | comments say what the code does |
| BASE-24 | pass | no git staging or commit |
| BASE-38 | pass | rustfmt only on the two changed files |
| BASE-51 | pass | no mutation done; pre-fix copy kept in backup/ |
| BASE-56 | pass | scope: finding 1, finding 2a; U+FFFD and Unicode-whitespace trimming are the same "never a different name than ssh's" rule |
| COST-26 | pass | related tests only: vr-remote lib + tests/master |
| COST-5 | pass | nothing left running |

## Left
- (none) S2-10b wires `names` into `GHost`.

DONE FR-GHOST

## Quick pass 1
D-SSH2-33 findings 1-3, tests first (3 new/changed tests red on 4cc08f5d, then green).
- crates/vr-remote/src/ssh/master.rs: `after_key` takes the text after the key and one separator, drops only a final `\r`; padding stays in the value and `one_word` refuses it. `plain_name` also refuses U+00AD, U+034F, U+180E, U+206A-206F, U+FFF9-FFFB, U+FE00-FE0F, U+E0100-E01EF, U+E0000-E007F, U+115F, U+1160, U+3164, U+FFA0. New `host_chars` refuses `' " ` $ \ ; & < > | ( ) { }` in hostname and hostkeyalias (not user).
- crates/vr-remote/tests/master.rs: padded-line test now expects Malformed; added `master_config_names_refuse_more_invisible_characters` and `master_config_host_names_refuse_shell_metacharacters`.
- Results: lib 107 ok, master 34 ok; clippy -D warnings clean; rustfmt --edition 2024 clean. Public API unchanged.
