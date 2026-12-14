# Review FR-OSSH10b (commit 6402d51, worktree .worktrees/fr-ossh10b)

Tools available: Bash, Read, Write, Skill, SendMessage, SubagentHandback.

**Verdict: CHANGES_REQUESTED** (1 major, 1 minor)

## Findings

[major] crates/vr-ide/src/ssh_conn/askpass.rs:261 — CWE-356: SSHFP mismatch now reaches the plain "first connection" dialog, and ssh's MITM warning is hidden
Data path: SSHFP record in DNS → ssh `verify_host_key` (sshconnect.c V_10_2_P1 l.1541-1553, same in V_9_6_P1 / V_8_4_P1) → `DNS_VERIFY_FOUND` without `DNS_VERIFY_MATCH` → `warn_changed_key()` + `Update the SSHFP RR in DNS…` go to **stderr only** → `check_host_key` → `HOST_NEW` → askpass gets the question with `No matching host key fingerprint found in DNS.` (l.1195-1199). "No SSHFP record" and "SSHFP record does not match" give the same askpass bytes.
Exploit: user has `VerifyHostKeyDNS yes|ask` and the host publishes SSHFP records, often with no known_hosts line since SSHFP replaces it. An on-path attacker presents its own key. ssh in a terminal prints `@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @` before asking. vr-ide reads master stderr only after exit (`classify_exit`, vr-remote/src/ssh/master.rs:505). So its dialog shows the friendly `hk_first` text ("first connection to …, check the fingerprint") with the attacker's fingerprint and no warning. Before this commit the state failed closed (D-SSH2-10). Nothing is accepted automatically, because the user must still choose Accept, so it is a weaker signal and not an automatic accept. A related problem appears on Cancel in the same state: the stderr has ssh's changed-key line followed by `Host key verification failed.`, so the failure is classed `HostKeyChanged` with an `ssh-keygen -R` hint, which does nothing here because known_hosts has no line to remove.
Impact: the one signal that SSHFP users rely on (ssh's own mismatch warning) is lost in the dialog. A TOFU accept of a MITM key is presented as a routine first connection.
Fix (leader/user to choose):
(a) When the DNS line is `HOST_KEY_DNS_NO_MATCH`, check the attempt's `stderr_tail()` (attempt.rs:151). Before the question, it holds only ssh's own lines, because the userauth banner comes later. If it has a line starting with `CHANGED_KEY_LINE` (or equal to `Update the SSHFP RR in DNS with the new host key to get rid of this message.`), refuse with a fixed reason such as "the key does not match the host's SSHFP record in DNS; check in a terminal". Add a unit test with the mismatch stderr and an e2e-free attempt test.
(b) Cheaper: carry a `dns_no_match` flag on `PromptClass::HostKey` and add one fixed en/vi line to the dialog: "ssh found no matching SSHFP record in DNS for this key". This covers both no-record and mismatch, but it can't tell the user which one happened.
(c) Return to failing closed for `No matching`. This breaks AC-4 for every `VerifyHostKeyDNS` user whose hosts have no SSHFP, which is the common case.

[minor] .ai-dev-team/workspace/qa-artifacts/FR-OSSH10b/probe/log.txt — evidence for D-SSH2-78 is partial
Scenario: the notes say the probe ran the different-type case "with and without VerifyHostKeyDNS, and again with a host certificate". `log.txt` only has `newtype-cert` / `newtype-cert-dns` headers, with no askpass call, which is correct. The plain different-type runs and the quoted ssh stderr (`REMOTE HOST IDENTIFICATION HAS CHANGED`, exit 255) are not saved anywhere.
Fix: save the probe's stderr/exit per case next to log.txt. The source supports the claim anyway (see below), so this is only an evidence gap.

## D-SSH2-78 check (official openssh-portable, tags V_8_4_P1, V_9_6_P1, V_10_2_P1)
The claim is confirmed. In `hostfile.c check_hostkeys_by_key_or_type`, for a non-certificate key, any `MRK_NONE` entry that is not `sshkey_equal` sets `HOST_CHANGED`, and there is no type filter. The same logic is in all three tags. `show_other_keys` (sshconnect.c) is the only source of `but keys of different type…`. It runs only under `HOST_NEW` and looks only at `MRK_NONE` entries, so it never finds one. A certificate with no CA goes to `fail:` → `goto retry` and is handled as a plain key. The question is therefore not reachable on these versions. The refused-by-test pinning is harmless.

## SEC-S2-16 adversarial check of the classifier change
- The DNS line is accepted only at `rest[0]` (directly after the fingerprint line). The next line must be one of the two other-names forms, nothing, or the end of the prompt. So a second DNS line, either order of the two DNS lines, or a DNS line after the other-names line, all fall to `Some(_) => None`.
- The match compares the whole line against two `&'static str` constants with `matches!`. There is no trim, prefix or substring matching. The tests cover case, spacing, CR, suffix and leading-space variants.
- The new constant carries no server bytes. A server's keyboard-interactive text carries ssh's `(user@host) ` prefix and fails at line 1, and kbd is also disabled by argv. The order matches sshconnect.c: fingerprint, [randomart], DNS, msg2, question. With VisualHostKey the randomart is still refused, which fails closed.
- The e2e test uses numeric 127.0.0.1, so ssh skips the DNS lookup and no query goes out.

## Files read
- crates/vr-ide/src/ssh_conn/askpass.rs (diff + host_key_question / fingerprint_line / classify)
- crates/vr-ide/src/ssh_conn/askpass_tests.rs (diff)
- crates/vr-ide/tests/ssh_e2e.rs (diff)
- crates/vr-ide/src/commands/ssh_dialogs.rs:380-425 (dialog body), crates/vr-remote/src/ssh/master.rs:460-540 (classify_exit), i18n vi_dialogs.toml hk_* keys
- notes 04_dev_FR-OSSH10b.md, probe/log.txt + helpers, decisions D-SSH2-10/64/77/78, threat model SEC-S2-15..17
- openssh-portable sshconnect.c / hostfile.c at the three tags (copies in qa-artifacts/FR-OSSH10b/review/src/)

## Rule check FR-OSSH10b
| Rule | Status | Evidence |
|---|---|---|
| SEC-S2-16 | pass | exact constants, fixed position rest[0], at most one; server-prefixed text → Other (askpass.rs:261-264, tests l.1189-1217, 1322-1358) |
| AC-4 (with VerifyHostKeyDNS) | pass | the dialog shows the saved host and the strictly parsed fingerprint (unit + real-sshd e2e). The mismatch sub-case is filed as the major finding above |
| BASE-1 | pass | 3 files, classifier + tests + one e2e; part (2) not built and justified by D-SSH2-78 |
| BASE-3 | pass | the notes show unit red (2 FAILED) and e2e red by mutation |
| BASE-6 | pass | comments describe the accepted forms and their source; no history |
| BASE-16 | pass | extends the existing `host_key_question`; reuses RealSshd/World |
| BASE-56 | pass | one constant + one match arm; no class built for a prompt ssh never sends |
| USER-21 | pass | placeholders only (h, h2, u@h, 192.0.2.10, 127.0.0.1, srv-dns) |

---

# Re-review FR-OSSH10b round 1 (diff 6402d51..48b117f, worktree .worktrees/fr-ossh10b)

Tools available: Bash, Read, Write, Skill, SendMessage, SubagentHandback.

**Verdict: CHANGES_REQUESTED** (1 major, 2 minor). Earlier major closed for the HOST_NEW case; earlier minor closed (probe/cases/ per-case stderr/exit saved).

## Findings

[major] crates/vr-remote/src/ssh/master.rs:544 — regression: an SSHFP mismatch on a host with a changed known_hosts key loses the F6 changed-key path
Scenario: user has `VerifyHostKeyDNS yes|ask`, no DNSSEC (the common case), and accepted the host key earlier, so it is in known_hosts. The key then changes (rotation with a stale SSHFP record, or an on-path attacker). sshconnect.c V_10_2_P1 l.1541-1559: `verify_host_key` prints warn_changed_key + `Update the SSHFP RR…`, then `check_host_key` → HOST_CHANGED prints warn_changed_key again + `Add correct host key in …` + `Offending … key in …:N` (l.1307-1313) → `Host key verification failed.`. `classify_exit` checks `SSHFP_UPDATE_LINE` first, so this is now `HostKeyDnsMismatch`. Before this diff it was `HostKeyChanged`. The result is that the F6 warning notice is no longer shown (actions.rs:629 returns without one), and the Details text gives no `ssh-keygen -R` hint even though a known_hosts line must be removed. model.rs:255 says "no known_hosts line to remove", which is wrong in this state. The `master_sshfp_mismatch_is_read_from_ssh_s_own_lines` test covers only the HOST_NEW stderr.
Fix: in `classify_exit`, return `HostKeyChanged` when ssh's own lines before the refusal also hold the HOST_CHANGED block (a `CHANGED_KEY_LINE` after the last `SSHFP_UPDATE_LINE`, or an `Offending ` / `Add correct host key in ` line). Keep `HostKeyDnsMismatch` for the SSHFP-only block. Add a test that uses the combined stderr. Fix the model.rs comment.

[minor] crates/vr-ide/src/ssh_conn/actions.rs:629 — the SSHFP-mismatch refusal gets no S10 warning notice. Its sibling, the changed key, gets one (UI spec F6 `hkc_notice`).
Scenario: an automatic reconnect after a network drop meets a mismatching SSHFP record. The only signal is the explorer row changing to `SSHFP mismatch`, and a user working in the editor may not see it. The spec has no row for this new class, so this is a parity gap, not a spec fail.
Fix: add a warning notice (an `hkd_notice` en/vi key in the `hkc_notice` form). The cost is 2 i18n keys and 1 match arm. The leader/user decides.

[minor] crates/vr-ide/src/i18n/ssh/en_explorer.toml:44 — the long row form is too wide for the explorer panel, so the Details affordance is never shown
Scenario: `host key does not match SSHFP · Details` needs 39 columns and the panel row allows about 37. The goldens at both 80x24 and 160x48 show only the short `SSHFP mismatch`, with no `· Details`, while the F6 row next to it shows `host key changed · Details` at 160x48. Nothing is clipped. The text just falls back early.
Fix: shorten the long form, for example `SSHFP mismatch · Details` / `SSHFP không khớp · Chi tiết`. This changes the 4 s1i goldens.

## Checks asked by the leader
1. Race closure: closed. ssh writes the warning with write(2) before it forks askpass (l.1551 before l.1559 → askpass). Bytes leave the non-blocking pipe only in `Shared::drain`, and both callers hold the `tail` lock. `now()` drains under that lock, so a byte written before the question is either in the tail or still in the pipe, where `now()` reads it. `a.stderr` is set in the same `Msg::Spawned` arm that sets `registered`, and questions are polled only when `registered`, so the `is_some_and` None branch cannot be reached for a polled question. `LogLevel=ERROR` is forced on argv, so a user's `LogLevel QUIET` cannot hide the warning. The warning is the last thing written before askpass, so the 16 KiB tail cannot cut it.
2. Fail closed: `host_key_dns_mismatch` only ever leads to `refuse()` + `set_verdict`. `outcome` treats it as blocking, so a later exit class cannot replace it with a non-blocking one. With exit HostKeyFailed, `host_key_end` is None, so the verdict wins. A restart always refuses (SEC-S2-19), and connector.rs keeps the exit's `HostKeyDnsMismatch` over the answers' `HostKeyUnknown`. A user Connect is a new attempt with the same check. The only real `MasterHandle` (attempt.rs:165) overrides the empty default.
3. Goldens: the 2 new s5 snapshots read correctly in en and vi, with Close only and no `ssh-keygen` / `known_hosts`. The 4 s1i changes each add the c2 row and nothing else. The width issue is the minor above.
4. Other stderr consumers: `tail()` still waits on `done`, which is set and notified by whichever caller reads EOF. No byte is lost or duplicated (it is read only into the tail). EAGAIN after another drain goes back to a blocking `poll`, so the loop does not busy-wait. FIONBIO applies only to the parent's read-end description. A read or poll error ends the thread as the old blocking read did.
5. The earlier red of `host_key_question_after_ssh_s_sshfp_mismatch_warning_is_refused` was a deterministic test bug, not a race. The panic was at attempt_tests.rs:1382:9 with message `HostKeyFailed`, which is the first loop iteration. In the current file, 1381 is `assert_eq!(w.failed(), …HostKeyDnsMismatch…)` and 1382 is `let id` (cannot panic), so the failing assert was a line after `failed()` that has since been removed. attempt_tests.rs mtime 16:19:52 falls between g_ide_sshconn.log (16:18:02) and g_ide_sshconn2.log (16:20:33). This matches the notes ("dropping a wrong automation assert on a user-started attempt"). The fake path is deterministic: `rig.tail` is set before `ask`, and `FakeMaster::stderr_now` reads it at call time.

## Files read
- full diff 6402d51..48b117f (33 files)
- crates/vr-ide/src/ssh_conn/registry.rs:560-800, 920-975 (step, on_question, outcome, set_verdict)
- crates/vr-ide/src/ssh_conn/actions.rs:600-645 (state_changed)
- crates/vr-remote/src/ssh/process.rs:130-215 (tail, spawn paths), master.rs:395-430 (argv)
- 02_ui-spec-ssh2.md F5/F6/S10 rows; notes 04_dev_FR-OSSH10b.md round 1; decisions D-SSH2-79/81
- qa-artifacts/FR-OSSH10b/g_ide_sshconn.log, review/src/V_10_2_P1_sshconnect.c:1530-1570, 1300-1320

## Rule check FR-OSSH10b round 1
| Rule | Status | Evidence |
|---|---|---|
| AC-4 | pass | no record → dialog (attempt test + e2e second half). Mismatch on HOST_NEW → refused as `Fail::HostKeyDnsMismatch`, no dialog (attempt, lifecycle, real-sshd e2e) |
| SEC-S2-16 | pass | `host_key_dns_mismatch` only refuses; askpass classifier and `Grants::decide` unchanged; no remote text can open or accept; jump-banner residual accepted D-SSH2-81 |
| BASE-1 | pass | every change serves D-SSH2-79 |
| BASE-3 | pass | r1_red_remote/r1_race_mutation/r1_red_ide/r1_e2e_mutation logs in notes |
| BASE-6 | fail (minor, part of the major) | model.rs:255 "no known_hosts line to remove" is wrong in the combined state; other comments describe behavior, no history |
| BASE-16 | pass | reuses classify_exit line model, CHANGED_KEY_LINE, MasterHandle, RealSshd/World; `Tail::push` factored, not copied |
| BASE-56 | pass | no new PromptClass/Refusal; check only at the one dialog site |
| USER-13 | pass | refusal decided by code from exact ssh lines |
| USER-21 | pass | placeholders only (host.example, localhost, 127.0.0.1, srv-sshfp, web-prod, 192.0.2.10) |

CHANGES_REQUESTED

---

# Re-review FR-OSSH10b round 2 (diff 48b117f..e95dc32, 18 files)

**Verdict: APPROVED.** All 3 round-1 findings are closed. Nothing new found.

## Round-1 findings
- [major] classify_exit with a combined SSHFP and changed-key block: **closed**. master.rs:545-556 classifies by the last ssh warning line before the refusal. In the combined stderr the HOST_CHANGED block comes after the SSHFP block (sshconnect.c l.1551 before l.1559 → l.1307), so the result is `HostKeyChanged`, which keeps the F6 notice and the `ssh-keygen -R` hint. SSHFP-only stays `HostKeyDnsMismatch`, and no warning line gives `HostKeyFailed`. Evidence:
  - The unit test in tests/master.rs uses the captured 10.2p1 bytes and asserts that `host_key_dns_mismatch` still matches.
  - The third e2e part with real ssh and the shim reaches `HostKeyChanged{hint ∋ ssh-keygen -R}` with no dialog and known_hosts untouched.
  - r2_red_remote.log and r2_red_e2e.log were red for the reason the finding gives.
  - The comments in model.rs:254-256 and master.rs:465-472 are now correct.
- [minor] SSHFP mismatch had no notice: **closed**. `Note::HostKeyDnsMismatch` is now a Warning with `hkd_notice` in en and vi. It has no `ssh-keygen` text, and it is shown once per state through the existing `seen` mechanism (actions_tests). The s10 goldens read correctly in both languages.
- [minor] row width: **closed**. The single text `SSHFP mismatch` uses the existing `detail_class`, so 160x48 shows `· Details` / `· Chi tiết` and 80x24 shows the bare text, the same as the other short rows. `row_hk_dns_mismatch_short` was removed and has no references left.

## Can remote text steer "last line decides" into a weaker class?
No. Both host-key mismatch classes block, have no accept, and now both give a warning notice.
- Remote text from the target server cannot appear before ssh's refusal: its userauth banner comes after host key verification, and a disconnect reason carries `SERVER_TEXT`, which cuts `own`.
- A jump host's banner arrives during the jump login, before the master starts key exchange through the channel. So it can only come before ssh's blocks, and the real block is still the last warning line.
- A banner can only turn a plain `HostKeyFailed` into one of the two blocking classes. That stronger direction is the residual already accepted in D-SSH2-81.
- Making a real changed key read as `HostKeyDnsMismatch` would need an exact SSHFP line between ssh's HOST_CHANGED block and its synchronous refusal. That is not reachable, and the result would still block.
- At question time `host_key_dns_mismatch` is unchanged, so it still matches any ssh warning line and only refuses.

## Files read
- full diff 48b117f..e95dc32
- explorer_ssh.rs:272-275 (`detail_class`)
- notes `## Fix round 2` (probe combined-{yes,ask}, red/green, design, failure cases)
- decisions D-SSH2-82
- qa-artifacts g2_*.log: the first snapshot_notices fail came before the s10 regeneration; g2_ide2 has 639 passed; guard exit 0

## Rule check FR-OSSH10b round 2
| Rule | Status | Evidence |
|---|---|---|
| AC-4 | pass | no record → dialog and mismatch → refusal both unchanged (attempt tests, e2e parts 1-2) |
| SEC-S2-16 | pass | classification by ssh's own exact lines only; every outcome blocking; question-time check unchanged and refuse-only; remote text cannot reach a weaker class (above) |
| BASE-1 | pass | only the 3 findings |
| BASE-3 | pass | r2_red_remote/ide/e2e logs fail for the finding's reason; green g2_* |
| BASE-6 | pass | comments describe the ordering rule and the classes, no history; model.rs comment fixed |
| BASE-16 | pass | reuses `detail_class`, the `seen` told-once mechanism, the hkc_notice form, the shim and RealSshd |
| BASE-56 | pass | one `find` over the existing line list, one Note arm, one i18n key removed |
| USER-13 | pass | class decided by code from ssh's line order |
| USER-21 | pass | placeholders only (web-prod, host.example, /home/user, [host.example]:2222, localhost) |

APPROVED
