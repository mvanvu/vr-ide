# Review FIX5-KEY: host-key advice names the server really contacted and gives a command that works
First review, side be. Diff `cfadb5d2` (parent 82b30c43) in `.worktrees/fix5-sc`, 21 files. By reading, plus `ssh -G` and `ssh-keygen -F/-R/-H` probes (OpenSSH 9.6p1) on scratch files, deleted after. No suite or build run. There is no sshd on this machine, so nothing was seen against a real changed key.
Tools: Read, Write, Bash, Skill, SendMessage, SubagentHandback.

**Verdict: APPROVED.** No blocker or major, 2 minors. O1-O5, F1 and F2 are closed.

## Answers
1. **Another key: no reachable case. Metacharacters: no.** Names come only from `ssh -G`, pass `host_name_ok` / `v6_ok` (letters, digits, `. _ - :`), and `checked_hint` rebuilds the command and compares it.

| Case | Result |
|---|---|
| Hashed known_hosts | works, except an upper-case IPv6 address: N1 |
| HostKeyAlias with a port | alias alone, as ssh stores it; an alias written `[x]:2222` gives no command |
| IPv6 zone | refused by `v6_ok`, no command |
| Several `Offending` lines | the last one before ssh's refusal; `Offending key for IP in` does not match |
| Jump host's lines | a ProxyJump child does not write to the `-E` file, the only one read |
| Cut output | `classify_exit` gives no changed-key class for a cut tail; in a whole one the file line follows the warning line |
| Translated output | ssh does not translate; other words would not give the changed-key class either |
| System file, `known_hosts2`, KnownHostsCommand | another path, no command |
| `~`, symlink in the path | ssh prints the expanded, unresolved path. For a linked `known_hosts`, `ssh-keygen -R` replaces the link with a file; the refused key is gone for ssh |
| `*.example` line | `-R` removes that whole line; it is the refused key, and ssh gives the same advice |

   Safe-side loss: a home path with non-ASCII letters is escaped by ssh, so it never matches and no command shows.
2. **`tried`: no wrong state found.** It is set after the only early return that keeps the old state, cleared while a connect waits, and read only in Busy and Failed with no live link. A user's cancel ends as Idle, which claims no server. A failed connect with a kept place names the server it tried, and Remove uses the place's own install id.
3. **`LastStop`: race-free.** Written whole, before `restart` returns and so before the stop is published. The early returns give `Other` or `Cancelled`, which read neither field. ssh's lines are read before the lock is taken; the UI thread clones and releases. Only a user action starts another restart after a stop.
4. **`take_back` cannot delete a wanted secret.** Ids are random and `save` never brings a removed id back (`Gone`). An edited entry, or one that fails its checks, is still listed, so it is not "gone"; a refused or busy file is not "gone" either. The other window's Remove deletes both kinds whatever the flags say, so either order ends with no secret. In the form the trigger is an entry missing from a readable list, whatever the keyring answered. In `on_up` it is `Gone` after a successful write only: N2.
5. **No guard is weakened.**
   - The two `Edited` tests keep their "nothing given, nothing stored, nobody asked" checks and only name the real reason.
   - `typed_secret_…` now has the entry in the store file, as in real use, and waits for the write to end. "Nothing stored before the login" is still there. The removed-entry case has its own test.
   - The four allow-list entries are exact, count 1, and none opens or writes a file. The `ssh-keygen` list is unchanged.
6. **Yes, clean.** No new log line. `Stored::Refused` carries a `Secret` that is never printed. The file name from ssh is compared, never shown. `ssh said:` still goes through `details()` and `sanitize`.

## Findings
```
[minor] N1 ssh_conn/attempt.rs:624 — the command finds nothing for an upper-case IPv6 address in a hashed known_hosts
Scenario: saved host `[2001:DB8::1]`, `HashKnownHosts yes` (the Debian/Ubuntu default), key changed → `ssh-keygen -R 2001:DB8::1` answers "not found" and the next connect is refused again. `ssh -G` lower-cases host names and aliases but not IPv6 addresses (probed), while ssh stores the lower-case form (from the OpenSSH source, not run). Probe on a hashed file: upper case not found, lower case removed. No other key is touched.
Fix: use `n.hostname.to_ascii_lowercase()` for the host name branch of `changed_key_hint`.
Test: `changed_key_hint(Some(&n(None, "2001:DB8::1", 22)))` gives `ssh-keygen -R 2001:db8::1`.
```
```
[minor] N2 ssh_conn/registry.rs:783 — a keyring write that timed out for a removed connection is not taken back (CWE-459, low)
Data path: typed secret → `store.set` gives `Timeout` while the service still finishes the write (`run`, Op::Set checks `gave_up` only before the write) → `Err(_) => Stored::Refused`; the store file is not looked at.
Scenario: connection removed in another window, and the keyring answers later than its limit → the secret stays and no list names it. Needs both at once. The form handles this case (`run_save` looks at the list whatever `set` answered); `on_up` does not.
Fix: on `Err(StoreError::Timeout | StoreError::Other(_))`, when `file.load()` is Ok and does not list the id, call `take_back` and send `Stored::Removed`.
```

## State of the earlier findings
| ID | State | Evidence |
|---|---|---|
| O1 | fixed | `shown()` uses `tried`; tests with 7 kinds of edit, 3 other ends, and the connection limit |
| O2 | fixed | no brackets on port 22, no fallback to the saved host; N1 is a small rest |
| O3 | fixed | the restart's own names reach `login_fail` through `LastStop`; mutation red |
| O4 | fixed | both paths, also when the delete fails; N2 is a small rest |
| O5 | fixed | `Edited` at all three places, body reworded in en and vi |
| F1 | fixed | `Unanswered::WrongKind`; without an edit it is still `NeedsInput` |
| F2 | fixed | kept place compared by install id with `forget::shared_with` |

## Older defects
None that can lose data, leak a secret or give wrong security advice.

For the leader: `docs/remote.md:51` says Details shows the command; it now shows none when the key is in another file. One short sentence would cover it.

## Files read
| File | Read |
|---|---|
| crates/vr-ide/src/commands/ssh_dialogs.rs | read |
| crates/vr-ide/src/commands/ssh_form.rs | read |
| crates/vr-ide/src/i18n/ssh/en_dialogs.toml | read |
| crates/vr-ide/src/i18n/ssh/vi_dialogs.toml | read |
| crates/vr-ide/src/remote/forget.rs | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_edited_en_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_edited_vi_80x24.snap | read |
| crates/vr-ide/src/ssh_conn/actions.rs | read |
| crates/vr-ide/src/ssh_conn/attempt.rs | read |
| crates/vr-ide/src/ssh_conn/attempt_tests.rs | read |
| crates/vr-ide/src/ssh_conn/connector.rs | read |
| crates/vr-ide/src/ssh_conn/flow_err_tests.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle_tests.rs | read |
| crates/vr-ide/src/ssh_conn/model.rs | read |
| crates/vr-ide/src/ssh_conn/registry.rs | read |
| crates/vr-ide/src/ssh_conn/secret_store.rs | read |
| crates/vr-ide/src/ssh_dialogs_tests.rs | read |
| crates/vr-ide/src/ssh_form_tests.rs | read |
| crates/vr-ide/tests/ssh_sources.rs | read |
| crates/vr-remote/src/ssh/master.rs | read |

"Read" means the whole diff of the file and the code around it. Also in parts, for callers: store.rs, askpass.rs, ssh/mod.rs, session.rs, ui/ssh_view.rs, welcome_ws.rs, vr-remote supervisor.rs.

## Rule check TFIX5-KEY
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | every hunk traces to O1-O5, F1, F2 or D-FIX5-15 |
| BASE-2 | pass | matches D-FIX5-13 and -15 and the amended S5 of the UI spec |
| BASE-3 | pass | red.log: 14 failed before the code; mutA, mutB1 and mutB2 red for their reasons |
| BASE-4 | pass | opened green3.log (750 passed), remote-lib.log (121), sources2.log (15), clippy.log. guards.log also holds one red `ssh_sources` test, the missing allow-list lines; sources2.log is the later green run |
| BASE-6 | pass | comments of the diff read: at most 3 lines, no history. The comment script found no base for this commit here, so its result is not used |
| BASE-9 | pass | names checked twice before the command; no secret in a log or text |
| BASE-16 | pass | `same_link`, `shared_with`, `Store::remove(id, true)` and `SecretNotDeleted` reused |
| BASE-20 | pass | `no_secret`, `set_no_secret` and the saved-host fallback have no user left |
| BASE-22 | pass | `hkc_body_plain` follows its neighbours, en and vi |
| BASE-23 | pass | connect and reconnect, row, notice, Details, copy, Remove and form save each tested |
| BASE-32 | pass | D-FIX5-4: no new start of a connect. -6: the restart still uses the live entry. -12: `shown()` still prefers the live entry. -13: O1-O4. -15: no command for another file, tested on connect and reconnect |
| BASE-42 | pass | new waits end on events of the rig; one 20 s cap in the form test |
| BASE-46 | n-o | not seen on a running app or with a real changed key; needs an sshd (qc or CI) |
| BASE-47 | pass | own search of `entry_of`, `named_entry`, `shown()`: the readers left on the saved entry use the name only |
| BASE-51 | pass | the mutated files are whole in the commit |
| BASE-56 | pass | one small enum, one record, one helper with two callers |
| COST-15 | pass | two snapshots, the ones the notes list; both compared with the text files, nothing clipped |
| COST-31 | pass | failure cases and self-review present; N1 and N2 are gaps inside listed cases |
| SEC-S2-9 | pass | binding checks unchanged; an edit during a connect gives nothing |
| SEC-S2-10 | pass | removed entry: secret deleted or its id pending; rest N2 |
| SEC-S2-18 | pass | still blocking, no accept action, command is text only, never for an unchecked name |
| SEC-S2-19 | pass | one grant per restart; `Edited` stops automation as `NeedsInput` did |
| SEC-S2-20 | pass | class and file read only from ssh's own lines; shown text sanitized; nothing logged |
| USER-21 | pass | made-up names only (host.example, real.example, web-prod) |
| USER-25 | pass | docs unchanged; the new texts are plain |

APPROVED

## Re-check quick pass 1
Diff `cfadb5d2..140fe08a` (5 files), by reading. No suite run; the developer's logs and probe output opened.

**Verdict: APPROVED.** N1 and N2 are fixed, no new finding.

- **N1, fixed. It cannot match another host's prompt.**
  - Only the letter case of ssh's own host name changes. `classify` still needs the whole prompt to be equal, user and port included, and the user keeps its case.
  - Host names and IPv6 digits do not depend on case, so two names that become equal are the same server. `ssh -G` already prints other host names and aliases in lower case (probed); only an IPv6 address changes.
  - A prompt is answered only for the connection's own master; a jump host's process is refused before the text counts. Which secret is given depends on the saved entry's binding, which this diff does not touch.
  - Gain: password sign-in and the unknown-key question now also work for an upper-case IPv6 host. The developer's probe with a real ssh shows both prompts in lower case and the hashed line replaced after removal, so the "not run" part of N1 is settled.
  - An IPv6 zone or an unchecked name still gives no command.
- **N2, fixed. It cannot delete a wanted secret, and it runs off the UI thread.**
  - The clean-up needs both an unsure answer (`Timeout`, `Other`) and a readable store file without the id. Removed ids never come back. An entry that is listed, edited or fails its checks keeps its secret, held for this run as before; a store file that cannot be read deletes nothing.
  - Write, file read and delete all run on the `vr-ide-keyring-store` thread; the UI thread only polls the channel.
  - The keyring worker takes one job at a time, so the delete runs after the late write. The notes' limit (a write landing after the delete) is left only for a service that finishes a call it already reported as failed.
- **docs/remote.md**: one plain sentence, correct.

### Files read
| File | Read |
|---|---|
| crates/vr-ide/src/ssh_conn/attempt_tests.rs | read |
| crates/vr-ide/src/ssh_conn/flow_err_tests.rs | read |
| crates/vr-ide/src/ssh_conn/registry.rs | read |
| crates/vr-remote/src/ssh/master.rs | read |
| docs/remote.md | read |

Also: askpass.rs (prompt matching), secret_store.rs (keyring worker).

### Rule rows touched
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | only N1, N2, their tests and the docs sentence |
| BASE-3 | pass | qp1-red1.log and qp1-red2.log red for their reasons; the `Timeout` case with a listed entry guards against deleting too much |
| BASE-4 | pass | opened: qp1-lib.log 438 passed, qp1-remote.log 122 and 45, qp1-sources.log 15, clippy clean. `remote_guard` was not run again: final gate |
| BASE-6 | pass | new comments short, no history |
| BASE-9 | pass | names still checked before the command; no secret in a log or text |
| BASE-32 | pass | D-FIX5-13 (removed connection keeps no typed password; command fits the refused key) and -15 hold |
| BASE-46 | n-o | the ssh half was probed by the developer; vr-ide itself not seen on a real changed key |
| BASE-47 | pass | own search: `hostname` is read only by `classify`, `host_key_question` and `changed_key_hint` |
| SEC-S2-9 | pass | binding untouched, exact prompt match kept |
| SEC-S2-10 | pass | the unsure write is covered too |
| SEC-S2-18 | pass | command works for upper-case IPv6 in a hashed file; still text only |
| SEC-S2-19 | pass | one grant per attempt, unchanged |
| USER-25 | pass | docs sentence |

APPROVED
