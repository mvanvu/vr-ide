# Review FIX5-HOST: a live SSH place names the server it is connected to
First review, side be. Diff `20cd3fa0..82b30c43` in `.worktrees/fix5-sc` (34 files). By reading, plus one lookup-only `ssh-keygen -F` probe on a scratch file (deleted). No suites run.
Tools: Read, Write, Bash, Skill, SendMessage, SubagentHandback.

**Verdict: APPROVED.** No blocker or major in the diff, 2 minors. Reading for points 1, 3 and 4 found older defects outside this row's scope ("while a link is live"); O1 to O3 are majors about host-key advice and need their own row.

## Answers
1. **Yes, host-key advice can still name another host, but not because of an edit while a link is live.** Live link: the hint, the body, the notice and the fallback of `checked_hint` all come from `shown()`. Host, port, user, sign-in, name, deleted, edited back and edited after the stop are covered. Jump hosts: safe. A changed key is read only from the master's own `-E` lines, which a ProxyJump child does not write; a jump prompt gives `jump_body`, which names no host. Three older cases remain: O1 (link not live), O2 (IPv6), O3 (`~/.ssh/config` alias).
2. **Race-free, cannot go stale.** `set_no_secret` writes verdict and flag under one lock. `restart` reads the flag while the guard of `lock(&answers.verdict).take()` is still held (it lives to the end of the `match`) and stores it before the stop is published. `Answers` is new per restart, so a late keyring answer cannot mark a later one. vr-remote never produces `NeedsInput` itself, so every such stop rewrites the flag. A prompt that set the verdict first keeps its reason. A new link gets a new flag.
3. **Wrong server: no.** The restart uses the live entry, the held copy and the keyring secret are checked by binding (id, host, port, user, sign-in), and a new Connect asks with the attempt's own entry. `shown()` only feeds texts. Stored for a connection that no longer exists: yes, older, O4.
4. **`on_keyring`: a real defect, minor, not acceptable wording.** See O5. The developer was right not to use `no saved password` there.
5. **Acceptable.** `needs password` says what is missing. Click on the row runs Connect, Enter opens the menu on Connect, and Details names it. `needs password · Connect` does not fit 17 cells, and `SSHFP mismatch` drops its action the same way.
6. **Live: yes.** The text compares the live entries; the clean-up compares the helper install id of the place's own server. When they disagree (alias or two names of one host) the clean-up keeps more than the text says, never less. Not live but with a kept place: F2.

Failure cases: old value after an edit: none while live. Message naming the wrong server: none while live; O1 and O5 otherwise. Endless wait: none added.

## Findings in the diff
```
[minor] ssh_conn/lifecycle.rs:399 — a password prompt refused after a sign-in edit no longer says "connection edited"
Scenario: connected with an agent key; the key stops working and the user edits the sign-in to Password; drop, Reconnect. The server's password prompt is refused as DefaultAuth, without the flag → "server asked for input · Details", and Details says "asked for a one-time code or other input" and to use a terminal. At 20cd3fa0 it was "connection edited · Connect", which is the way out. Connect is still first in the menu.
Fix: carry the refusal's class instead of a bool (missing secret / secret prompt this sign-in does not answer / other). Show Edited for the first two when `v.edited()`; keep NeedsInput for `NotAsked`.
```
```
[minor] ssh_conn/actions.rs:821 — Remove of a connection with a kept place, not live, compares the edited entry (older, same function)
Scenario: edit, drop, Connect to the new host fails: `live` is None, the old server's place is kept. `named_entry` gives the edited host, `cleanup` works on the kept place → S7 can name or miss a shared server. Nothing is deleted wrongly: `holder` decides by install id.
Fix: with a kept place, compare by that place's `install_id`, as `forget::shared_with` does.
```

## Older defects, not in the diff (for the board)
```
[major] O1 ssh_conn/registry.rs:480, actions.rs:388 — a failed connect that is edited blames the new host's key (CWE-451)
Scenario: Connect to host.example fails with a changed key (never live). The user edits the host, or did so while the attempt ran. The state stays, the entry changes → the row and Details say "The host key of moved.example is not the one saved … someone may be intercepting"; moved.example was never contacted. An edit during the attempt also puts it in the notice. The command still names host.example, except for an IPv6 host, where O2's fallback gives `ssh-keygen -R moved.example` and removes a valid key.
Fix: keep the last attempt's entry on ConnView while its Failed state shows, and let `shown()` / `named_entry` use it when not live. Also corrects the host in O5.
```
```
[major] O2 commands/ssh_dialogs.rs:462, 471 — the removal command never works for an IPv6 host on port 22
Scenario: `changed_key_hint` builds the right `ssh-keygen -R 2001:db8::1`. `keygen_command` only accepts `'[2001:db8::1]:22'`, so `checked_hint` drops the hint → the dialog shows and copies the bracket form, which known_hosts does not hold. Probe: `-F '[2001:db8::1]:22'` exit 1, `-F 2001:db8::1` exit 0. With an alias to an IPv6 HostName it names the alias.
Fix: no brackets on port 22 in `keygen_command`; `ssh_dialogs_tests.rs:536` asserts the wrong form today.
```
```
[major] O3 ssh_conn/lifecycle.rs:465 — a reconnect's command ignores HostName / HostKeyAlias
Scenario: saved host `web`, config HostName 10.0.0.5, key changed after a drop → `ssh-keygen -R web`, while the key is saved under 10.0.0.5: nothing is removed, or an unrelated `web` line is. The next Connect shows the right command.
Fix: `restart` already has `m.names()` (connector.rs:170). Hand it over beside `no_secret` and pass it to `changed_key_hint`.
```
```
[medium, CWE-459] O4 ssh_conn/registry.rs:755 — a password typed for a connection another window removed stays in the keyring
Scenario: live here, removed in another window (its secrets deleted, id off `pending_delete`), drop, Connect, password typed → `store.set` succeeds, `set_secret_flag` returns Gone and is ignored → nothing in vr-ide lists or deletes it any more (SEC-S2-10). Possible before; `no saved password · Connect` now leads there.
Fix: on `Gone`, delete the secret just stored. The "deleted" case of `a_reconnect_without_a_stored_secret_says_so_and_connect_asks_for_it` can assert it.
```
```
[minor] O5 ssh_conn/registry.rs:902, 988, 1603 — an Edit saved while Connect waits for the secret reads "server asked for input"
Scenario: Connect, the keyring asks to unlock, Edit saved, unlock → Details: "moved.example asked for a one-time code … (ssh moved.example)". The server asked only for the password, and it was host.example. Rare; the next Connect works.
Fix: `Fail::Edited` at the three places, with a body that does not say "after it connected". One text more, en and vi.
```
O1 to O3 fit one row (attempt.rs, connector.rs, registry.rs, lifecycle.rs, ssh_dialogs.rs). If D-FIX5-12 is meant to cover failed connects too, O1 belongs in this row as a fix round.
Proposed test for O1: Connect ends `HostKeyChanged`, edit the host, Details; the body must not hold moved.example.
Leader: `02_ui-spec-ssh2.md` needs a row for `no saved password / passphrase · Connect`; the proposed capabilities.md line is right.

## Files read
| File | Read |
|---|---|
| crates/vr-ide/src/commands/explorer_ssh.rs | read |
| crates/vr-ide/src/commands/ssh_dialogs.rs | read |
| crates/vr-ide/src/commands/ssh_form.rs | read |
| crates/vr-ide/src/commands/welcome_ws.rs | read |
| crates/vr-ide/src/explorer_tests.rs | read |
| crates/vr-ide/src/i18n/ssh/en_dialogs.toml | read |
| crates/vr-ide/src/i18n/ssh/en_explorer.toml | read |
| crates/vr-ide/src/i18n/ssh/en_form.toml | read |
| crates/vr-ide/src/i18n/ssh/vi_dialogs.toml | read |
| crates/vr-ide/src/i18n/ssh/vi_explorer.toml | read |
| crates/vr-ide/src/i18n/ssh/vi_form.toml | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_en_160x48.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_en_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_vi_160x48.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_vi_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_no_secret_passphrase_en_160x48.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_no_secret_passphrase_en_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_no_secret_passphrase_vi_160x48.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_no_secret_passphrase_vi_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_no_secret_passphrase_en_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_no_secret_passphrase_vi_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_no_secret_password_en_80x24.snap | read |
| crates/vr-ide/src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_no_secret_password_vi_80x24.snap | read |
| crates/vr-ide/src/ssh_conn/actions.rs | read |
| crates/vr-ide/src/ssh_conn/connector.rs | read |
| crates/vr-ide/src/ssh_conn/flow_err_tests.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle.rs | read |
| crates/vr-ide/src/ssh_conn/lifecycle_tests.rs | read |
| crates/vr-ide/src/ssh_conn/model.rs | read |
| crates/vr-ide/src/ssh_conn/registry.rs | read |
| crates/vr-ide/src/ssh_dialogs_tests.rs | read |
| crates/vr-ide/src/ssh_form_tests.rs | read |
| crates/vr-ide/src/ui/ssh_view.rs | read |
| docs/remote.md | read |

Also read for the checks: askpass.rs, attempt.rs, secret_store.rs, store.rs (parts), remote/lifecycle.rs, remote/forget.rs, vr-remote master.rs and supervisor.rs (parts).

## Rule check TFIX5-HOST
| Rule | Result | Evidence |
|---|---|---|
| AC-5 | pass | no change to the question or the cycle; Reconnect still runs the live entry's `Restarter` |
| BASE-1 | pass | every hunk traces to the name or the missing-secret reason; connector.rs, registry.rs, ssh_view.rs, welcome_ws.rs are in the widened scope (board 01:37) |
| BASE-2 | pass | D-FIX5-12: row, Details, warning, notice, tab and Welcome use `shown()`; `LoginStop` unchanged |
| BASE-3 | pass | red.log 6 failed on the base; mutation.log 4 failed, the changed-key test with `-R moved.example` |
| BASE-4 | pass | final.log 892 passed, 0 failed; sources.log 36 and 15 passed; clippy.log clean |
| BASE-6 | pass | `rule-checks.sh comments`: ok |
| BASE-9 | pass | no secret in a text or log; new texts take sanitized host and fixed words |
| BASE-16 | pass | `same_link`, `changed_key_hint`, `secret_word` reused; the copy of `expected_kind` is gone |
| BASE-20 | pass | `mismatch_word` has no user left; `same_link` is used in registry.rs only |
| BASE-22 | pass | `row_no_secret`, `_short`, `st_no_secret`, `no_secret_body` follow their neighbours, en and vi |
| BASE-23 | pass | row, SSH tab, Welcome, Details, notice, Copy Command, Connect and Remove tested; a password prompt after a sign-in edit is not (F1) |
| BASE-32 | pass | compared D-FIX5-4 (nothing reconnects by itself: no new start), D-FIX5-6 (Reconnect to the dropped server: restart entry unchanged), D-FIX5-12 (names, `edited`, missing secret), D-FIX5-5 (row only: unchanged) |
| BASE-42 | pass | new waits end on events of the rig; no new fixed deadline |
| BASE-46 | n-o | not seen on a running app or a real sshd; qc's walk and CI |
| BASE-47 | pass | own search of `v.entry`, `entry_of`, `registry::list`: the other readers use the name only or the attempt's entry |
| BASE-51 | pass | mutation in one file; `shown()` is whole in the commit |
| BASE-56 | pass | one enum value, one flag, one accessor |
| COST-15 | pass | 4 changed and 8 new snapshots, the ones the notes list |
| COST-31 | pass | failure cases and self-review present; O1, O3 and O5 were declared by the developer |
| GOLDEN-1 | pass | all 12 compared: the 4 changed ones gain only the new row; long form at 160, short at 80 (17 of 17 cells in vi), nothing clipped; Details text equals the toml |
| SEC-S2-9 | pass | binding checks unchanged (`give_secret`, `on_up`) |
| SEC-S2-10 | pass | unchanged by the diff; older gap O4 |
| SEC-S2-18 | pass | live link: warning and command name the contacted entry, no accept action; older gaps O1, O2, O3 |
| SEC-S2-19 | pass | one grant per restart; `NoSecret` still stops automation (`stops` from `state_of`) |
| USER-21 | pass | placeholders only (host.example, moved.example, web-prod) |
| USER-25 | pass | docs/remote.md: two short sentences |

APPROVED
