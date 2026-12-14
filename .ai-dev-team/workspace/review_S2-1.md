# Review S2-1 (spike, notes only) — reviewer opus

Tools available: Read, Write, Bash, Skill, SendMessage, SubagentHandback (no Edit, no TaskStop: the rig's sshd ran as `timeout` children of one script and were killed by their own pids).

Re-run (own keys, own shims built from the spike's C sources, ports 50411/50412 only, `setsid -w`, stdin /dev/null, no DISPLAY): `qa-artifacts/S2-1/review/rig.sh` → `rig.log`; cargo via run-heavy → `review/heavy.log`. Confirmed: host-key confirm reaches askpass (argc 1, `SSH_ASKPASS_PROMPT` unset, no `/dev/tty`), `yes` → 1 line in known_hosts; kbd prompt `(user@127.0.0.1) Password: `; option B `cargo tree -i {tokio,async-io,zbus,async-std,smol,futures-executor,openssl-sys} -e normal` → no match. After the run: 0 listeners on 50411/50412, 0 rig sshd. Logs masked (`user`, `/home/user`, `<R>`); rig configs holding the login were deleted.

## Findings

[major] 04_dev_S2-1.md:158 (classify table, HostKeyConfirm) and :188-193 (S6 decisions) — user ssh config changes the host-key prompt, the table refuses it
Scenario: `~/.ssh/config` has `VisualHostKey yes` → the prompt carries 11 randomart lines (`rig.log` 33-47); `FingerprintHash md5` → `MD5:69:90:…` (`rig.log` 61). The table's "nothing else" / SHA256 rule refuses both → AC-4's dialog never shows for these users; every new host fails with "host key unknown".
Fix: add to S6 / D-SSH2-8 (master argv, before the auth words): `-o VisualHostKey=no -o FingerprintHash=sha256` — proven to win over later words and config (`rig.log` 67-79: SHA256, no art). `VerifyHostKeyDNS` adds a "… host key fingerprint found in DNS." line (uncertain, not run: needs DNS): allow exactly those two lines in the table or name the refusal.

[major] decisions.md D-SSH2-8 (b) / 04_dev_S2-1.md:190-193 — cases the ruling leaves undefined
Scenario: (1) config `StrictHostKeyChecking accept-new` → unknown key accepted by ssh with no dialog (`rig.log` 253-265), AC-4 dialog skipped; (2) config `UserKnownHostsFile /dev/null` + `no` → with the forced `ask`, every user connect shows S4, Accept is never remembered (`rig.log` 203-252), and every automatic reconnect stops at "host key unknown" (SEC-S2-17) — AC-10 never reconnects for that entry, with no text saying why.
Fix: extend D-SSH2-8: accept-new kept as configured (Q3), named in S5 Details; S2-10 reads `userknownhostsfile` from `ssh -G -N` (prints `/dev/null`, `rig.log` 293) and shows a fixed reason ("your ssh config does not keep host keys; vr-ide asks at each connect and cannot reconnect on its own"). Leader/user decides; no code change in S2-1.

[minor] D-SSH2-8 (b) — override depends on a separate `ssh -G` run
Scenario: a `Match exec`/`Match localnetwork` block that evaluates differently between the `-G` call and the master spawn yields `no` in the real run → changed key + key auth logs in (baseline `rig.log` 132-157).
Fix: always emit `-o StrictHostKeyChecking=<v>`: `yes` when `-G` says `true`, `accept-new` when `accept-new`, else `ask`.

[minor] 04_dev_S2-1.md:181-182 — "new anonymous session/process keyring" is ambiguous
Scenario: joining a new session keyring is inherited by every child (local terminals, helper, ssh); possessor-only then grants read to all of them.
Fix: name the process keyring (`KEY_SPEC_PROCESS_KEYRING`, not inherited by children, gone at exit) for the "this run only" case.

[minor] 04_dev_S2-1.md:200 — resolved SSH_ASKPASS path checks only the file
Scenario: a group-writable parent directory lets another account swap the binary after the start check; the swapped program runs as our uid, passes SO_PEERCRED and ppid checks and can fake the version field.
Fix: at start and each attempt, check every ancestor dir: owner root or uid, no group/other write (sticky root dirs excepted), same rule as control.rs.

[minor] dbus-secret-service-4.2.1/src/session.rs:316-319, 283-286 — CWE-338 DH private key and AES IV from `fastrand`
Impact: low (a same-uid bus monitor can read unlocked items anyway); the same crate is under option A too. Fix: record as accepted risk under SEC-S2-5 in the threat model; no change to option B.

Notes (no finding): the spike's scratch scripts/configs (gitignored) still hold the real login and home path — logs and notes are clean; `capture.log` `nomatch-shk-yes` is exit 0 because `accept-new` wrote `kh_empty` first, the row's evidence is `capture2.log` `strict-yes-unknown`. No audit tool or audit command in the profile: SEC-S2-29 audit goes to S2-5 qc.

## D-SSH2-8 ruling
(a) Safe and complete: config `LogLevel QUIET` + `-o LogLevel=ERROR` → full marker, exit 255 (`rig.log` 110-129); `-G` shows `loglevel ERROR`.
(b) Safe for the case it targets: config `no` + forced `ask` + key auth → exit 255, marker, no askpass call (`rig.log` 159-180; also under a `Match host` block, 181-200). Incomplete: accept-new, `/dev/null` and the `-G` dependence (findings 2-3), plus the two display options of finding 1. A `-o` from the saved entry cannot occur (SEC-S2-3: no free argv text; only Target fields) — n-a.
Crate option B: confirmed (tree above).

## Files read
- .ai-dev-team/workspace/04_dev_S2-1.md, 02_tasks-ssh2.md (S2-1 row), 02_plan-ssh2.md, 02_threat-model-ssh2.md (SEC-S2-1..30), decisions.md (D-SSH2-1..8), 01_spec-ssh2.md (AC-3..5)
- qa-artifacts/S2-1: capture{,2,3}.{sh,log}, askpass.sh, ssh_config, cfg_quiet, sshd_pam_config, getspnam_shim.c, fake_pam.c, heavy.sh, opt_b/Cargo.toml, keyutils_run{1,2}.log, ss_private.log, procexe.log
- ~/.cargo/registry dbus-secret-service-4.2.1/src/session.rs

## Rule check S2-1
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | password/passphrase/kbd prompts verbatim; kbd `(u@h) ` prefix re-run `rig.log` 100; recipe §6 rig re-built from its sources: password login exit 0 (`rig.log` 2-22), kbd login exit 0 (`rig.log` 82-102) |
| AC-4 | fail | confirm reaches askpass with REQUIRE=force, no tty (`rig.log` 12-16), B1 stands; finding 1 (VisualHostKey/md5 refused), finding 2 (accept-new, /dev/null) |
| AC-5 | pass | changed key → 255 + marker, no askpass; QUIET and `no` gaps closed by D-SSH2-8 (re-run proven) |
| SEC-S2-5 | pass | option B: dbus-secret-service crypto-rust + linux-keyutils only, free attributes (`ss_private.log` 22); minor 6 |
| SEC-S2-6 | pass | ServiceUnknown/FileNotFound timings, Locked/IsLocked, bounded prompt via `connect_with_max_prompt_timeout` |
| SEC-S2-7 | pass | `3f010000` → `3f000000`, invalidate-then-unlink (`keyutils_run2.log`); minor 4 |
| SEC-S2-11 | pass | `procexe.log` (v1/v2, dumpable 0 → EACCES); minor 5 |
| SEC-S2-13 | pass (partial) | `ssh -V` on stderr, `-G -N`, master TT `?`; setsid → S2-6 tty-probe |
| SEC-S2-16 | pass | table classes + exact-match rules; kbd text imitating local prompts always `(`-prefixed |
| SEC-S2-17 | fail | finding 1: HostKeyConfirm rule refuses prompts shaped by VisualHostKey / FingerprintHash |
| SEC-S2-18 | pass | marker verbatim; D-SSH2-8 (a)/(b) proven in re-run |
| SEC-S2-29 | pass | `cargo tree -i` tokio/async-io/zbus/async-std/smol/futures-executor/openssl-sys: no match (`review/heavy.log`); libdbus named; audit → S2-5 qc |
| USER-21 | pass | notes and logs: `user`, `192.0.2.10`, `<S>`, `/home/user`, `id_example`; deny-list section absent in local.md; scratch scripts noted |

CHANGES_REQUESTED

## Re-check
Read: the notes' `## Fix round 1` table, the classify table (l.149-163), the decisions for S2-5/S2-8/S2-10/S2-6/S2-9 (l.165-234), and D-SSH2-8 amended (decisions.md, last line); `render.sh`, the templates and `bash -n` on every rig script. No rig run.

| # | Status | Where |
|---|---|---|
| 1 major (VisualHostKey / FingerprintHash) | closed | S6-3 l.199-203 forces `-o LogLevel=ERROR -o VisualHostKey=no -o FingerprintHash=sha256` before the auth words; HostKeyConfirm row l.158 states the precondition; Other row l.159 refuses randomart/MD5 if they ever appear |
| 2 major (accept-new, /dev/null) | closed | S6-4 l.204-210 keeps accept-new and names it in S5 Details; S2-10 bullet l.189-193 reads `userknownhostsfile`, fixed reason, automatic reconnect stops with it |
| 3 minor (`-G` dependence) | closed | S6-4: always an explicit `-o StrictHostKeyChecking=<v>` (`true`→yes, accept-new kept, else ask) |
| 4 minor (keyring fallback) | closed | S2-8 l.185-188: process keyring, never a new session keyring |
| 5 minor (askpass path parents) | closed | S2-9 l.223-227: every parent folder up to `/`, at start and each attempt |
| 6 minor (fastrand, CWE-338) | closed | S2-5 l.172-176 + D-SSH2-8 amended: accepted risk under SEC-S2-5 |
| USER-21 scratch | closed | configs are `<S>`/`<U>` templates rendered into `<S>/run`; `grep -rl -a` (binaries included) for the login, the home path and the hostname over `qa-artifacts/S2-1`, the notes and this file → 0 files each |

The notes can now be used to brief S2-5, S2-6, S2-9 and S2-10: each decision names its argv words, error names, keyring calls and test.

Two non-blocking points for the S2-9 brief (new evidence; the fix round did not cause them):

[minor] 04_dev_S2-1.md:158, 229-233 — the VerifyHostKeyDNS wording can be pinned, not left open
Scenario: `strings /usr/bin/ssh` (9.6p1) holds `%s host key fingerprint found in DNS.` and the fill words `Matching` / `No matching`, so the line is `Matching host key fingerprint found in DNS.` or `No matching host key fingerprint found in DNS.`, after the fingerprint line. The table row allows "optional DNS line(s)" while the test case leaves "allow or refuse" open. If S2-9 picks one way and S2-10 assumes the other, the code and its test disagree.
Fix: allow exactly `Matching …` once, after the fingerprint line. Refuse `No matching …`, which fails closed (SSHFP records exist but none match). Use these strings in the test and drop the "unverified" mark.

[minor] 04_dev_S2-1.md:158 — the HostKeyConfirm rule does not cover a host whose known key is of another type
Scenario: the same binary has `can't be established` followed by `%s` and `but keys of different type are already known for this host.`. When the server offers a key type that known_hosts does not hold for that host, line 1 has no final `.` and a second line follows. The rule refuses it, so the row shows "host key unknown" with no reason (fails closed, not a hole). I missed this in round 1.
Fix: keep the refusal and name it in the table's Other row. S2-10 shows the fixed reason "a key of another type is already known for this host; check it in a terminal".

## Rule check S2-1
| Rule | Result | Evidence |
|---|---|---|
| AC-3 | pass | round 1 evidence unchanged; recipe now renders templates (`render.sh`, `bash -n` OK) |
| AC-4 | pass | findings 1-2 closed (S6-3, S6-4, S2-10 bullet); DNS and different-type variants: minor notes above |
| AC-5 | pass | S6-3 `LogLevel=ERROR`, S6-4 explicit `StrictHostKeyChecking` (no `no` reachable) |
| SEC-S2-5 | pass | option B; fastrand accepted risk recorded (S2-5 bullet, D-SSH2-8 amended) |
| SEC-S2-6 | pass | unchanged from round 1 |
| SEC-S2-7 | pass | process-keyring fallback, invalidate then unlink |
| SEC-S2-11 | pass | parent-folder rule added to the path check |
| SEC-S2-13 | pass (partial) | unchanged; setsid → S2-6 tty-probe |
| SEC-S2-16 | pass | classify table exact-match rules unchanged |
| SEC-S2-17 | pass | prompt shape fixed by forced words; DNS and different-type lines: minor notes above |
| SEC-S2-18 | pass | marker survives config QUIET (round 1 re-run) |
| SEC-S2-29 | pass | round 1 `review/heavy.log`; audit → S2-5 qc |
| USER-21 | pass | 0 files with the login, home path or hostname in `qa-artifacts/S2-1`, notes or review |

APPROVED
