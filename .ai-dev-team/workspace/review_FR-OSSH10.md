# Review FR-OSSH10 (code + security) — OpenSSH 10 host key fingerprint line

Diff: `git -C .worktrees/fr-ossh10 show 897213d` (askpass.rs +10/-4, askpass_tests.rs +99). Notes: `04_dev_FR-OSSH10.md`.

Verdict: **APPROVED**

## Findings

No blocker, major or minor findings in the diff. Checked and clean:
- Remote text cannot reach the new form (focus 1). The change touches only line 2 (`fingerprint_line`). Line 1 is still anchored at byte 0 of the prompt: `The authenticity of host '<host_key_name(g_host)> (<address>)' can't be established.` (askpass.rs:242-253). The last line must be `HOST_KEY_LAST`, and the middle lines are still the fixed DNS / other-names set (askpass.rs:255-275). Server-authored askpass text always comes behind ssh's `(%s@%s) %s` prefix: the string is in the 10.2p1 binary, and the 10.2 binary's password-change prompts are fixed (`Enter %.30s@%.128s's old password: `). Banner and keyboard-interactive name/instruction text go to stderr, not askpass. So a 10.x-shaped line from a server cannot start a prompt that matches line 1, and the test `(u@h) {captured}` → Other pins this. Accepting the question sends only `yes`, never a stored secret, and `Grants::decide` is unchanged.
- The 10.x branch is exact: `" key fingerprint is"` + `": "` + `SHA256:` + 43 `[A-Za-z0-9+/]` and end of line. A trailing `.`, a missing space, a doubled colon or space, `" : "`, and anything appended fail. The 17 negatives in `the_openssh_10_fingerprint_line_is_exact` cover these cases. The 10.2p1 binary has exactly `%s key fingerprint is: %s`.
- 9.x still exact (focus 2). The new code accepts the same set as the old `split_once(" key fingerprint is ")` + `strip_suffix('.')`. The shorter needle could only match earlier inside the key type, and the key type is restricted to `[A-Z0-9-]`, so both versions reject that case the same way. The `' '` + body + `'.'` path is the old rule unchanged, and the 9.x tests are unchanged.
- No widening by substring or regex, and no trimming. `KEY_TYPE_MAX` and `SHA256_LEN` are unchanged. The `(N additional names omitted)` line in 10.2 starts with four spaces, so `is_other_name` accepts it as before.
- Red-first evidence exists. `qa-artifacts/FR-OSSH10/unit-red.log` shows `1 passed; 2 failed`, and `e2e-before.log` shows `0 passed; 3 failed`, both before the change.

## Out-of-scope judgement

Both cases predate this task (9.6 behaves the same) and both fail closed. In both, today's row says "`{host}` asked for a one-time code or other input that vr-ide does not answer" (`ssh_conn.input_body`). That text blames the server for a question that ssh itself asks.

1. `No matching host key fingerprint found in DNS.` (the 10.2 format is `%s host key fingerprint found in DNS.` with `Matching` / `No matching`). **Product defect. Needs a row (low priority).** It appears only when the user's ssh_config sets `VerifyHostKeyDNS` (default no). vr-ide does not override that option, so the state is reachable. AC-4 then fails, and the user gets a misleading message. The line is ssh's fixed text in a fixed position, and no server bytes are in it. The user still decides from the fingerprint, which the dialog parses strictly. Accepting `No matching …` as a second exact constant next to `HOST_KEY_DNS_MATCH` adds no trust in remote text. Row: add the constant and a test for each form.
2. `… can't be established` + `\nbut keys of different type are already known for this host.` **The refusal is acceptable behaviour. The message is a minor defect and needs a decision.** It happens when known_hosts already holds a different key type for the host, for example after the server replaced its key type, or when a MITM offers a type the client has not pinned. A one-click Accept dialog here would downgrade a signal that OpenSSH itself flags (the `WARNING: %s key found for host` lines go to stderr, and the dialog would hide them). So refusing is the safer default, like SEC-S2-18's caution. But "asked for a one-time code" is wrong. Proposed decision: keep the refusal and classify the case as its own fixed class (exact line 1 + exact `but keys …` line). The row would then show "host offers a new key type; other key types for this host are already known — check it in a terminal (`ssh <target>`)". The alternative is a dialog with an explicit warning. The user should pick, so this needs a row after a D-entry, not a silent change.

The fake-ssh `hostkey-new` prints only the 9.x shape. That is fine: the unit test holds the captured 10.2 question byte for byte.

## Files read
- `crates/vr-ide/src/ssh_conn/askpass.rs` (lines 180-320: `classify`, `host_key_question`, `fingerprint_line`, `is_host_address`, `is_other_name`)
- `crates/vr-ide/src/ssh_conn/askpass_tests.rs` (diff hunk, +99)
- `crates/vr-ide/src/commands/ssh_dialogs.rs:565-575` and `i18n/ssh/en_dialogs.toml:22` (NeedsInput text, for the out-of-scope judgement)
- `$TEAM_WS/04_dev_FR-OSSH10.md`, `$TEAM_WS/02_threat-model-ssh2.md` SEC-S2-16..20, `$TEAM_WS/01_spec-ssh2.md` AC-1..9
- `strings` of the local OpenSSH_10.2p1 ssh binary (prompt format strings)

## Rule check FR-OSSH10
| Rule | Status | Evidence |
|---|---|---|
| SEC-S2-16 | pass | Only line 2 changed. Line 1 is still anchored to the entry's `ssh -G` host, plus the fixed DNS / other-names set and the fixed last line (askpass.rs:242-275). Server prompts are always behind `(%s@%s) ` (10.2 binary). Test `(u@h) {captured}` → Other, another host → Other, 17 near-miss lines → Other. `Grants::decide` untouched. |
| SEC-S2-15 | pass | The diff touches only `fingerprint_line` and its doc comment. `admit`, ProcView, socket dir and modes are unchanged (`git show 897213d --stat`: 2 files). |
| AC-4 | pass | The 10.2p1 question now gives `HostKey{ED25519, SHA256:…}`, which reaches registry.rs's dialog unchanged. The notes' e2e-after.log shows `real_sshd_unknown_host_key_asks_and_changed_key_blocks` ok on 10.2p1. Exceptions: the DNS-mismatch and different-type cases (Out-of-scope judgement). |
| AC-5 | pass | The changed-key path (exit 255 marker) is not touched by the diff. The second half of the same e2e test is ok on 10.2p1 (notes, e2e-after.log). |
| BASE-1 | pass | 2 files, both in the board row's file list. No unrelated change. |
| BASE-3 | pass | unit-red.log `1 passed; 2 failed` (Other ≠ HostKey), e2e-before.log `0 passed; 3 failed`, both before the code change. |
| BASE-6 | pass | Comments at askpass.rs:232-237 and 281-284 name the two ssh format strings by version. No bug-history wording. |
| BASE-16 | pass | Reuses `host_key_prompt`, `fp_line`, `host_key_class`, `entry_with`, `g_host_with`, `FP`, `NOT_KNOWN`. Adds one helper, `fp_line_10`. |
| BASE-56 | pass | One `match` on `": "` vs `' '`…`'.'`. No new option, regex or abstraction. |
| USER-21 | pass | Tests use `h`, `[h]:2222`, `192.0.2.10`, `u`, `myalias`. The notes name only 127.0.0.1 probe ports and repo paths. |
