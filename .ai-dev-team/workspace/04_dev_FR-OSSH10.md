# FR-OSSH10 An unknown host key never reaches the host key question on OpenSSH 10.2p1

Mode: bug (reproduce first). Side: be. Worktree `.worktrees/fr-ossh10`, branch `team/fr-ossh10`, base ec30583.

- Files changed: see ## Files changed (2 files, both in the brief's list; no other file edited)
- Tests added: `askpass_tests.rs::the_openssh_10_host_key_question_is_recognized`, `askpass_tests.rs::the_openssh_10_fingerprint_line_is_exact`
- Commands run + result: see ## Evidence
- Deviations from the plan: none
- Out-of-scope issues noticed: see ## Out of scope

## Progress
- step 1: read merge log `qa-artifacts/MERGE-S2-26-int/ssh_e2e.log` (7 passed / 3 failed; all 3 time out waiting for the host key question, state `Failed{NeedsInput{jump:false}, "Host key verification failed."}`), S2-1 spike notes (9.6p1 prompt shapes), `askpass.rs::classify`.
- step 2: captured the OpenSSH 10.2p1 askpass prompt with a throwaway sshd + askpass logger (`qa-artifacts/FR-OSSH10/probe/`), own known_hosts under that folder, `-F /dev/null`; ~/.ssh untouched.
- step 3: reproduction run of the 3 e2e cases started (before any change).

## Diagnosis
Evidence (probe, OpenSSH_10.2p1, `SSH_ASKPASS_REQUIRE=force`, no tty, `-o LogLevel=ERROR -o VisualHostKey=no -o FingerprintHash=sha256`):
- askpass gets argc = 1, `SSH_ASKPASS_PROMPT` unset (same as 9.6p1, so ssh gives no fixed signal for this prompt; `confirm()` calls `read_passphrase(msg, RP_ECHO)` only).
- prompt bytes:
  `The authenticity of host '[127.0.0.1]:50422 ([127.0.0.1]:50422)' can't be established.`⏎
  `ED25519 key fingerprint is: SHA256:<43 chars>`⏎
  `This key is not known by any other names.`⏎
  `Are you sure you want to continue connecting (yes/no/[fingerprint])? `
- 9.6p1 (S2-1 spike (1)) line 2 was `ED25519 key fingerprint is SHA256:<43 chars>.`
- OpenSSH source, `sshconnect.c` `check_host_key()`: V_9_6_P1 `"%s key fingerprint is %s."`; V_10_2_P1 `"%s key fingerprint is: %s"` (colon added, final period dropped). Every other line of the question (host line, DNS line, other-names lines, closing question) is the same format string in both.
- The password prompt `<user>@<host>'s password: ` is unchanged on 10.2p1 (probe, second askpass call), `SSH_ASKPASS_PROMPT` unset.

Root cause: `askpass.rs::fingerprint_line` accepts only the 9.6 form (`split_once(" key fingerprint is ")` then `strip_suffix('.')`), so on 10.2 the whole question classifies as `PromptClass::Other` → `Refusal::NotAsked` → askpass answers no → ssh exits 255 `Host key verification failed.` → `NeedsInput{jump:false}`; the dialog never shows.

Fix: `fingerprint_line` accepts exactly ssh's two fixed forms, `<TYPE> key fingerprint is SHA256:<43>.` (≤ 9.x) and `<TYPE> key fingerprint is: SHA256:<43>` (10.x), nothing else; both pinned in unit tests. The text matched is ssh's own format string around locally computed values (key type name, SHA256 of the key); no server-authored text can produce line 1 (keyboard-interactive prompts are prefixed `(<user>@<host>) ` by ssh), and the first line still has to name the entry's own host as `ssh -G` resolved it (SEC-S2-16 unchanged).

## Failure cases
- prompt classified by remote-controlled text: test `crates/vr-ide/src/ssh_conn/askpass_tests.rs::the_openssh_10_host_key_question_is_recognized` (the 10.x question behind ssh's `(u@h) ` keyboard-interactive prefix → Other; another host's 10.x question → Other); existing `classify_matches_only_the_exact_spike_forms`, `the_host_key_prompt_must_name_the_entrys_host` unchanged.
- a version-specific prompt shape not pinned in tests: tests `askpass_tests.rs::the_openssh_10_host_key_question_is_recognized` (captured 10.2p1 question + 9.6p1 question for the same entry), `askpass_tests.rs::the_openssh_10_fingerprint_line_is_exact` (17 near-miss 10.x lines incl. the two forms mixed → Other), existing `the_fingerprint_is_sha256_with_exactly_43_characters` keeps the 9.6 rules.
- jump-host prompts keep working (FR-JUMP, `PromptClass::JumpHost` from the /proc tree): existing tests `askpass_tests.rs::a_jump_hosts_prompt_stays_open_until_refused_and_is_never_written`, `the_masters_own_child_is_never_a_jump_prompt`, `grants_refuse_a_jump_host_prompt_and_still_answer_the_masters_own` in the related run; the change does not touch admit/ProcView.
- a host key answer sent to a prompt that is not ssh's own host key question: test `the_openssh_10_fingerprint_line_is_exact` + the 9.x malformed-line tests (every other text → Other → Refusal::NotAsked).
- changed key blocks (AC-5): e2e `real_sshd_unknown_host_key_asks_and_changed_key_blocks` second half on 10.2p1 (stderr marker, no prompt).
- server/API ownership, size limits, outward call time limit: n-a: no new entry path, input or outward call; the classifier input is already bounded by the 8 KiB askpass request limit.
- files and shared data (concurrent writer, crash halfway): n-a: no file is written by the change.
- step 4: reproduction run (before fix) 0 passed / 3 failed, same panics as the merge log: `qa-artifacts/FR-OSSH10/e2e-before.log`.
- step 5: unit tests written (red run started, code unchanged).
- step 5 result: red run `qa-artifacts/FR-OSSH10/unit-red.log`: the_openssh_10_host_key_question_is_recognized FAILED (left Other, right HostKey{ED25519, SHA256:…} on the captured 10.2p1 question), the_openssh_10_fingerprint_line_is_exact FAILED (same, on the final positive assertion), the_fingerprint_is_sha256_with_exactly_43_characters ok; 1 passed / 2 failed.
- step 6: fix in `askpass.rs::fingerprint_line` (two fixed forms); rustfmt on the two changed files; green run (lib ssh_conn::, clippy, 3 e2e cases) started.
- step 7: green: lib ssh_conn:: 312 passed; clippy vr-ide -D warnings clean; 3 e2e cases 3 passed; guard passed; whole ssh_e2e target 10 passed.

## Files changed
- `crates/vr-ide/src/ssh_conn/askpass.rs` — `fingerprint_line` accepts ssh's 9.x form `<TYPE> key fingerprint is SHA256:<43>.` and 10.x form `<TYPE> key fingerprint is: SHA256:<43>`, nothing else; doc comments of `fingerprint_line` and `host_key_question` name both forms.
- `crates/vr-ide/src/ssh_conn/askpass_tests.rs` — helper `fp_line_10`, tests `the_openssh_10_host_key_question_is_recognized`, `the_openssh_10_fingerprint_line_is_exact`.
- Not edited: registry.rs, askpass_child.rs (no change needed: the class is computed only in `classify`), connector.rs / lifecycle*.rs / flow_err_tests.rs / vr-remote (S2-26b's files).

## Readers
`PromptClass::HostKey{key_type, fingerprint}` is read by `askpass.rs` `Grants::decide` (l.406 → `Decision::AskHostKey`), `registry.rs:743` (shows the host key dialog with it), `connector.rs:238` (unattended restart: refuses `AskHostKey` as `HostKeyNotUserStarted`). The values have the same shape on both versions (`ED25519`, `SHA256:<43>`), so no reader changes; the e2e `real_sshd_unknown_host_key_asks_and_changed_key_blocks` walks the dialog with the 10.2p1 values.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| prompt shapes of 9.6p1 | `04_dev_S2-1.md` (1), HostKeyConfirm row | reused as the 9.x reference; unchanged |
| test helpers for host key prompts | `askpass_tests.rs` (`host_key_prompt`, `fp_line`, `host_key_class`, `entry_with`, `g_host_with`, `FP`, `NOT_KNOWN`) | reused; one new helper `fp_line_10` |
| a fake ssh with the 10.x shape | `capabilities.md` (fake-ssh `hostkey-new`) | not changed: it prints the 9.x shape, which still classifies; the real 10.2p1 shape is covered by the real-sshd e2e and the captured-prompt unit test |
| nothing new reusable built | — | no capabilities.md line |

## Evidence
Probe (`qa-artifacts/FR-OSSH10/probe/`, throwaway sshd on 127.0.0.1:50422 with its own host key, `-F /dev/null`, own known_hosts; host key and known_hosts removed after; sshd stopped by its own pid file): `probe/log.txt` holds the od dump of the 10.2p1 question and the password prompt, `SSH_ASKPASS_PROMPT=<unset>` both times.

Before (BASE-37 replay of the merge-check cases, `qa-artifacts/FR-OSSH10/e2e-before.log`):
```
test kill_9_of_vr_ide_tui_while_asking_leaves_no_ssh_within_2_s ... FAILED
test sec_s2_28_canary_sweep_add_test_connect_drop_reconnect_disconnect_remove ... FAILED
test real_sshd_unknown_host_key_asks_and_changed_key_blocks ... FAILED
timed out waiting for the host key question; states [("srv-k", Failed { fail: NeedsInput { jump: false }, details: Some("Host key verification failed.") })]; dialog None; notices []; form ["closed"]
test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 7 filtered out; finished in 151.97s
```
Red unit (`unit-red.log`): 2 new tests FAILED (`left: Other`, `right: HostKey { key_type: "ED25519", fingerprint: "SHA256:YcNn…" }`), `test result: FAILED. 1 passed; 2 failed`.

After:
```
# cargo test -p vr-ide --lib -- ssh_conn::            (unit-green.log)
test result: ok. 312 passed; 0 failed; 2 ignored; 0 measured; 1839 filtered out; finished in 15.23s
# cargo clippy -p vr-ide --all-targets -- -D warnings  (clippy.log)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1m 02s
# cargo test -p vr-ide --test ssh_e2e -- <the 3 cases>  (e2e-after.log)
test kill_9_of_vr_ide_tui_while_asking_leaves_no_ssh_within_2_s ... ok
test real_sshd_unknown_host_key_asks_and_changed_key_blocks ... ok
test sec_s2_28_canary_sweep_add_test_connect_drop_reconnect_disconnect_remove ... ok
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out; finished in 8.11s
# guard: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings  (guard.log)
guard=0; Finished `dev` profile [unoptimized + debuginfo] target(s) in 28.27s
# cargo test -p vr-ide --test ssh_e2e  (whole target, once; e2e-full.log)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 8.52s
```
All cargo commands ran through `run-heavy.sh` as background tasks, CARGO_TARGET_DIR=`qa-artifacts/FR-OSSH10/target`. rustfmt ran only on `askpass.rs` and `askpass_tests.rs`. Nothing left running (`pgrep -af qa-artifacts/FR-OSSH10` empty after the runs).

## Out of scope
- `askpass.rs` `HOST_KEY_DNS_MATCH` accepts only `Matching host key fingerprint found in DNS.`; ssh (9.6 and 10.2) also prints `No matching host key fingerprint found in DNS.` with VerifyHostKeyDNS, and `... can't be established` + `but keys of different type are already known for this host.` when another key type is known. Both still classify as Other → refused (fail closed, unchanged by this task). A product decision whether to ask the user in those cases; not changed here.
- `crates/vr-remote/tests/bin/fake-ssh` `hostkey-new` prints the 9.x shape only; fine for the fake, noted for the leader.

## Self-review
- Every changed line traces to the fingerprint line shape; no other prompt rule moved (DNS, other names, host line, closing question untouched).
- The 10.x branch adds no tolerance: exact `": "` then the SHA256 body, no period; the 9.x branch is byte-identical in what it accepts (`" "` + body + `"."`). Mixed forms (`is: X.`, `is X`) and spacing variants → Other (17 negatives).
- SEC-S2-16: the class still comes only from ssh's own fixed format; line 1 must name the entry's host from `ssh -G`; a server text arrives behind `(<user>@<host>) ` and is Other (test). No host key answer can go to another prompt: `Grants::decide` unchanged.
- SEC-S2-15: socket admission (`admit`, /proc parent tree, token, uid) untouched; JumpHost tests in the green run.
- 9.6p1 kept: all pre-existing 9.x tests pass unchanged; the machine has only 10.2p1, so the 9.6 shape is proven by the unit tests (from the S2-1 capture and the 9.6p1 source), not a live run.
- Comments describe both ssh format strings; no history wording.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: askpass.rs 14 lines, askpass_tests.rs +99; both in the brief's file list |
| BASE-3 | pass | e2e-before.log 0/3, unit-red.log 2 new tests FAILED for Other≠HostKey before the code change; green after |
| BASE-4 | pass | ## Evidence holds the trimmed unit, clippy, e2e and guard output |
| BASE-5 | pass | every cargo command via run-heavy.sh in background tasks; nothing left running (pgrep empty) |
| BASE-6 | pass | comments in askpass.rs l.231-236, 281-284 name ssh's two format strings; no history text |
| BASE-9 | pass | classifier stays exact-match, fail closed to Other; tests the_openssh_10_fingerprint_line_is_exact, the_openssh_10_host_key_question_is_recognized |
| BASE-14 | pass | long runs as background tasks, turn ended, no wait loops |
| BASE-15 | pass | stopped only the probe sshd I started, by its own pid file; no pkill/killall |
| BASE-16 | pass | ## Reuse table |
| BASE-17 | pass | no install; system ssh/sshd as found |
| BASE-18 | pass | no sub-agents started |
| BASE-19 | pass | notes created before the first change, ## Progress steps 1-7 |
| BASE-21 | pass | probe log scrubbed to SSH_ASKPASS* names; throwaway host key deleted; no secret in notes |
| BASE-24 | pass | no git add/commit/stash/restore run |
| BASE-25 | pass | guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` as written: guard=0 (guard.log) |
| BASE-32 | pass | D-SSH2-16, D-SSH2-18, D-SSH2-53 untouched (hint, askpass shape, jump prompt → NeedsInput{jump}); D-SSH2-63/64 files not edited |
| BASE-37 | pass | the 3 merge-check cases replayed before (e2e-before.log, same panics as MERGE-S2-26-int/ssh_e2e.log) and after (e2e-after.log 3 ok) |
| BASE-38 | pass | rustfmt on askpass.rs and askpass_tests.rs only |
| BASE-46 | pass | e2e-after/e2e-full/guard ran after the last code edit (rustfmt) on the worktree tree ec30583 + diff |
| BASE-47 | pass | ## Readers |
| BASE-49 | pass | ssh behaviour learned from the OpenSSH source (sshconnect.c V_9_6_P1 / V_10_2_P1) and a real run, no --help probing |
| BASE-51 | pass | no mutation experiment: the red came from writing the tests before the code |
| BASE-54 | pass | target, logs and probe only under qa-artifacts/FR-OSSH10/ |
| BASE-56 | pass | the diff adds only the second fixed form; no option or abstraction |
| COST-1 | pass | heavy commands via run-heavy.sh |
| COST-3 | pass | no sleep loops (one 0.5 s pause after starting the probe sshd, no loop) |
| COST-8 | pass | reads and runs batched; one edit pass per file plus rustfmt |
| COST-10 | pass | related set: askpass_tests (in lib ssh_conn::), ssh_e2e (host key flow) |
| COST-13 | pass | probe scripts under qa-artifacts/FR-OSSH10/probe |
| COST-16 | pass | full logs under qa-artifacts/FR-OSSH10/, only summaries read |
| COST-26 | pass | 3 e2e cases, lib ssh_conn:: filter, clippy, whole ssh_e2e once at the end |
| COST-31 | pass | ## Failure cases written before code; ## Self-review |
| COST-37 | pass | one target dir, shared by all runs of this task |
| COST-39 | pass | no leaked processes after the e2e runs (pgrep empty) |
| AC-3 | pass | real_sshd_unknown_host_key_asks_and_changed_key_blocks ok on 10.2p1 (unknown key asks the user) |
| AC-4 | pass | same test + sec_s2_28_canary_sweep… ok (accept then connect) |
| AC-5 | pass | real_sshd_unknown_host_key_asks_and_changed_key_blocks second half ok (changed key blocks, no prompt) |
| USER-13 "vr-ide code is the primary decision maker; every decision code can make deterministically is made by code." | pass | the version shape is decided by code (two exact forms), no model or user step added |
| USER-21 "tests, test data, comments and notes never name the user's other projects, customers, hosts, key files, accounts or company; use neutral placeholders (host.example, 192.0.2.10, id_example, /home/user)." | pass | new tests use `h`, `[h]:2222`, `192.0.2.10`, `u`; notes name only 127.0.0.1 test ports and repo paths |

n-a: BASE-2 (no API contract changed) · BASE-7 (no commit in this task) · BASE-8 (no dependency change) · BASE-10 (merged into COST-26) · BASE-11, BASE-13 (no tree-wide git operation, no untracked file deleted; probe files are this task's own under qa-artifacts) · BASE-12 (nothing written outside the repo but qa-artifacts) · BASE-20 (nothing removed) · BASE-22 (no new config or env name) · BASE-23 (one entry path: askpass socket → classify; restart path reads the same class, connector.rs:238, unchanged) · BASE-26 (no rewrite) · BASE-27, BASE-30 (no shared database or demo data) · BASE-28 (no third-party code changed) · BASE-29, BASE-40, BASE-41 (no browser session, outward write or credential) · BASE-31 (no container) · BASE-33 (no remote environment state relied on) · BASE-34 (one step denied: setsid in the probe; reran the probe without it — the Bash tool has no tty, so ssh still used askpass) · BASE-35, BASE-52 (leader rules) · BASE-36 (no app scope change) · BASE-39 (no schema) · BASE-42 (no test settings changed) · BASE-43 (no access rule) · BASE-44 (no client fake flow) · BASE-45 (AC text unchanged) · BASE-48 (no machine state claimed beyond ssh -V and pgrep, quoted) · BASE-50 (developer role) · BASE-53 (no stored value) · BASE-55 (no screen added; the flow is in the existing ssh_e2e suite) · COST-2, COST-4, COST-9 (merged / role) · COST-5 (no browser or server left; probe sshd stopped) · COST-6, COST-7 (no UI or API data read) · COST-11 (one-spec e2e command used) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules) · COST-14 (no CI wait) · COST-15, COST-17 (no goldens) · COST-18 (no full-suite run) · COST-19, COST-20, COST-21, COST-24 (qc rules) · COST-23 (no run over 30 min) · COST-25 (no load) · COST-28 (no flake) · COST-30 (reviewer rule) · COST-38 (profile build_mode per-task)

Threat-model rows (the notes-table check takes only PACK-n IDs, so these sit below the table as in S2-26b):
- SEC-S2-15 pass — admit/ProcView, token and socket untouched; jump tests a_jump_hosts_prompt_stays_open_until_refused_and_is_never_written, the_masters_own_child_is_never_a_jump_prompt, grants_refuse_a_jump_host_prompt_and_still_answer_the_masters_own in the 312 ok (unit-green.log).
- SEC-S2-16 pass — the class comes only from ssh's two fixed format strings (9.x `"%s key fingerprint is %s."`, 10.x `"%s key fingerprint is: %s"`), SSH_ASKPASS_PROMPT is unset for this prompt on both versions (probe/log.txt, S2-1); line 1 must name the entry's host from `ssh -G`; the_openssh_10_host_key_question_is_recognized: the 10.x question behind ssh's `(u@h) ` keyboard-interactive prefix → Other, another host's → Other; Grants::decide unchanged, so a host key answer goes only to a HostKey class.
