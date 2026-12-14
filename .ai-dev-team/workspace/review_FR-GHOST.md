# Review FR-GHOST — fix round 1 re-check (9486ba73..4cc08f5d)

Scope: round-1 diff only (crates/vr-remote/src/ssh/master.rs, crates/vr-remote/tests/master.rs), QC FR-GHOST findings 1 / 2a / 2b, developer notes "## Fix round 1", logs qa-artifacts/FR-GHOST/r1-{red,test,check,clippy}.log (red: both new tests failed on 9486ba73; green: lib 107, master 32; check/clippy 0).

## Earlier findings
- QC 1 [major] control / BIDI / format characters accepted: **fixed**. `plain_name` refuses every `char::is_control` (C0, DEL, C1) and the full UAX #9 explicit bidi set (U+061C, U+200E/F, U+202A-202E, U+2066-2069). Tests cover each class at the start, middle and end of all three names.
- QC 2a [minor, uncertain] leading `-`: **fixed, and the rule is right**. OpenSSH's own `valid_hostname` / `valid_ruser` refuse a leading `-`, POSIX logins cannot start with one, and a config `HostName -x` never resolves. Refusing it closes safely: the caller gets `Malformed(key)`. Note: `ssh-keygen -R -x` would take `-x` as the value of `-R`, not as an option, so the `-R` hint was never at risk. The rule protects any later positional argv use.
- QC 2b [minor, uncertain] port `0022`: **resolved, I agree with the developer**. `ssh -G` prints the port with `dump_cfg_int` (`%s %d`), so ssh never prints leading zeros, and reading `0022` as 22 can never give a number other than the one ssh uses. No finding.

## Answers to the brief
1. Refused set: complete for SEC-S2-17/18 (ESC / C0 / C1 / BIDI). Not complete for "invisible format" as the doc comment claims (finding 2). Shell metacharacters pass into the copy-paste hint (finding 3).
2. `after_key`: ssh prints `printf("%s %s\n", key, value)`, the raw value with no quoting or escaping (`argv_split` already removed the config quotes). So quotes and backslashes are literal parts of ssh's value, and keeping them is correct. The only deviation is trimming the value's own leading and trailing space or tab (finding 1).
3. See QC 2a / 2b above.
4. Public API unchanged. The diff touches only private functions (`after_key`, `one_word`, `plain_name`, `NamesReader::read`) and the doc of `SshNamesError::Malformed`. `MasterConfig.names`, `SshNames` and `SshNamesError` keep the same shape for S2-10b.

## Findings

[minor] crates/vr-remote/src/ssh/master.rs:181 — `after_key` trims whitespace that is part of ssh's value
Scenario: ssh_config `HostKeyAlias "pinned "` (or `User " deploy"`). `ssh -G` prints `hostkeyalias pinned ` and ssh looks up `pinned ` in known_hosts. FR-GHOST reads `pinned`, so the hint names a different known_hosts key. For `user`, the S2-9b prompt match compares `deploy` with ssh's ` deploy@host's password:` and refuses, which fails closed. This is the same "never a different name than ssh's" defect the round fixed for NEL/NBSP. Reachable only with a quoted, padded value in the user's config.
Fix: take the value as the text after the key and exactly one `' '`, dropping only a final `'\r'`. A remaining leading or trailing space or tab then fails `one_word` and gives `Malformed`. Change tests/master.rs:728-730 (the padded line) to expect `Malformed`, because ssh never pads its own output.

[minor] crates/vr-remote/src/ssh/master.rs:195 — the invisible-character list misses other format and filler characters its doc promises to refuse
Scenario: `HostKeyAlias github.com` followed by the tag characters U+E0001 / U+E0020-E007F looks like `github.com` in the changed-key hint. The same goes for U+00AD, U+034F, U+180E, U+206A-206F, U+FFF9-FFFB, variation selectors U+FE00-FE0F / U+E0100-E01EF, and the Hangul fillers U+115F, U+1160, U+3164, U+FFA0. vr-ide's `ui::safe_text` does not catch these either. This is not an escalation, because only the config author can set these characters.
Fix: add those ranges to `hidden`, plus one test row each for a tag character, the soft hyphen and a variation selector. Or narrow the doc to "control and BIDI characters".

[minor] crates/vr-remote/src/ssh/master.rs:195 — shell metacharacters reach the copy-paste `ssh-keygen -R` hint
Scenario: ssh never resolves `HostKeyAlias`, so `HostKeyAlias x';id;'` still connects. On a changed key, the hint `ssh-keygen -R '[x';id;']:…'` runs `id` when the user pastes it. Only the config author can trigger this, and that author already has ProxyCommand, so it is not an escalation. It is still the one place vr-ide turns a name into shell text.
Fix (pick one): `plain_name` refuses OpenSSH's `valid_hostname` set `'`, `"`, `` ` ``, `$`, `\`, `;`, `&`, `<`, `>`, `|`, `(`, `)`, `{`, `}` for `hostname` and `hostkeyalias`. Or S2-10b shell-quotes the name (`'` → `'\''`). Either way, record the choice for S2-10b.

Note for S2-10b, not a finding here: when `HostKeyAlias` is set, ssh stores and looks up the key under the bare alias with no `[ ]:port` (sshconnect.c `get_hostfile_hostname_ipaddr`). So the hint must be `ssh-keygen -R <alias>` whatever the port.

## Files read
- .ai-dev-team/workspace/qa-artifacts/_briefs/common.txt
- .ai-dev-team/workspace/05_qc_report.md (QC FR-GHOST)
- .ai-dev-team/workspace/02_threat-model-ssh2.md (SEC-S2-16..19)
- .ai-dev-team/workspace/04_dev_FR-GHOST.md
- .ai-dev-team/workspace/decisions.md (D-SSH2-16, D-SSH2-18)
- .ai-dev-team/workspace/02_tasks-ssh2.md (S2-10b row)
- .worktrees/fr-ghost crates/vr-remote/src/ssh/master.rs (140-330), round-1 diff of crates/vr-remote/tests/master.rs
- crates/vr-ide/src/ui/safe_text.rs (`is_unsafe_char`, reuse check)
- qa-artifacts/FR-GHOST/r1-red.log, r1-test.log, r1-check.log, r1-clippy.log

## Rule check FR-GHOST
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-17 | pass | all C0/DEL/C1 and UAX #9 bidi controls → Malformed (master.rs:195; test master_config_names_refuse_control_bidi_and_invisible_characters); the dialog shows store fields anyway |
| SEC-S2-18 | pass | names reaching the hint are free of terminal and bidi controls and leading `-`; shell quoting of the hint is S2-10b's (minor 3) |
| BASE-16 | pass | `safe_text` is in vr-ide (not a vr-remote dependency) and is a display filter; the new private predicate is justified in the notes' Reuse table |
| BASE-3 | pass | r1-red.log: both new tests fail on 9486ba73 for the stated reason |
| BASE-56 | pass | change limited to the findings; U+FFFD and Unicode-space handling serve the same rule |
| COST-31 | pass | the Failure cases list matches the diff; padded-value case is a separate minor (finding 1) |
| API (S2-10b contract) | pass | pub types and the `names` field unchanged |

APPROVED

## Quick pass 1 re-check (4cc08f5d..e5415648, D-SSH2-33)

Scope: the quick-pass diff only (master.rs, tests/master.rs) and the developer's "## Quick pass 1" notes.

### Earlier findings
- Minor 1 (edge whitespace trimmed): **fixed.** `after_key` keeps the text after exactly one separator and drops only a final `\r`. A padded value or a line with leading space or tab now gives `Malformed`: `Some(("", _))` → `" "`, which `one_word` refuses. Tests cover double space, trailing space, space then tab, and a leading tab or space. The single-separator CRLF line still parses.
- Minor 2 (invisible characters): **fixed.** The list now refuses U+2060-206F, U+00AD, U+034F, U+180E, the Hangul fillers, U+FFF9-FFFB, U+FE00-FE0F, U+E0000-E007F and U+E0100-E01EF. The test checks each range's ends and middle at the start, middle and end of each name.
- Minor 3 (shell metacharacters): **fixed as D-SSH2-33 chose.** `host_chars` refuses `' " ` $ \ ; & < > | ( ) { }` in hostname and hostkeyalias only. This is the same set as OpenSSH's `valid_hostname`. Whitespace is already refused by `one_word`.

### Nothing valid is now refused
- `user o'brien` passes, because `user` goes through `plain_name` only (asserted in a test).
- `fe80::1` and `2001:db8::1` pass as hostname and alias. `ssh -G` prints IPv6 without brackets, `%` scope ids are not refused, and neither are `@`, `_`, `.`, `-` or non-ASCII letters.
- `hostkeyalias none` passes `host_chars` and still maps to `None`.

### API
Unchanged. Only the private `after_key`, `plain_name`, `host_chars` and `NamesReader::read` changed; `MasterConfig.names`, `SshNames` and `SshNamesError` keep their shape.

### Findings
[minor] crates/vr-remote/src/ssh/master.rs:170 and :180 — two doc comments are now out of step with the code
Scenario: The public doc of `SshNamesError::Malformed` does not list the new reason "(hostname, hostkeyalias) holds a shell metacharacter", so S2-10b cannot learn it from the type. The `after_key` doc says "A line that does not start with the key gives a value that is never a word", which is not true. Dispatch uses the first `split_whitespace` word, so `\x0buser deploy` or `user<NBSP>x deploy` is read as user `deploy`. No user is affected: `ssh -G` starts every line with its own key name and a value cannot hold `\n`.
Fix: add the metacharacter reason to the `Malformed` doc. Either drop the `after_key` sentence, or make `after_key` take the key and return `""` unless the line's text before the first separator equals the key (`eq_ignore_ascii_case`).

[minor] qa-artifacts/FR-GHOST — the quick pass saved no logs
Scenario: The notes claim "red 3 fails on 4cc08f5d; master 34/0". r1-test.log still shows 32 and the red run's log is missing. Only r1-check.log and r1-clippy.log were rewritten. I read the diff and the tests agree with it, but I did not rerun them (COST-2).
Fix: keep `q1-red.log` and `q1-test.log` next to the r1 logs, or name their paths in the notes.

### Rule check FR-GHOST (quick pass 1)
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-17 | pass | control, BIDI and the wider invisible set → Malformed; tests master_config_names_refuse_control_bidi_and_invisible_characters and master_config_names_refuse_more_invisible_characters |
| SEC-S2-18 | pass | hint names are free of controls, invisible characters, a leading `-` and shell metacharacters (host_chars; test master_config_host_names_refuse_shell_metacharacters) |
| BASE-3 | pass (logs missing) | red run described in the notes; no q1 log file (minor 2) |
| BASE-56 | pass | change limited to the three minors D-SSH2-33 chose |
| API (S2-10b contract) | pass | pub types unchanged |

APPROVED
