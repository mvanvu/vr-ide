# FR-OSSH10b ssh's DNS line and the different-key-type question

Tools available: Bash, Read, Edit, Write, Skill, Agent, ToolSearch (deferred: WebFetch, TaskStop, Monitor, ...), claude-artifacts MCP (not used).

## Progress
- step 0: notes created; read askpass.rs classifier, registry/connector refusal paths, ssh_dialogs Details body, review_FR-OSSH10 out-of-scope judgement, threat model SEC-S2-16/17.
- step 1: probe on OpenSSH_10.2p1 (`qa-artifacts/FR-OSSH10b/probe/`, throwaway sshd 127.0.0.1:50423 with its own host key, `-F /dev/null`, own known_hosts files, GlobalKnownHostsFile=/dev/null, askpass answers `no`; ~/.ssh untouched). DNS line captured; different-type question NOT reachable (see Evidence / Deviations).
- step 2: red tests written in askpass_tests.rs (DNS forms + 10.2p1 captured DNS question).

- step 3: green code in askpass.rs (second exact constant `HOST_KEY_DNS_NO_MATCH`, matched by `matches!` on the whole line beside `HOST_KEY_DNS_MATCH`).
- step 4: real-sshd case `real_sshd_unknown_host_key_asks_with_verify_host_key_dns` added to tests/ssh_e2e.rs; made red by reverting the match arm (copy in qa-artifacts/FR-OSSH10b/askpass.rs.green).

## Deviations from the plan
- Part (2) of the row (own class + row text "new key type; check in a terminal" for `… can't be established` + `but keys of different type are already known for this host.`) is NOT built. Its premise (review_FR-OSSH10 "9.6 behaves the same" for a reachable state) does not hold: on OpenSSH 10.2p1 (probe) and by source on 8.4p1, 9.6p1, 10.2p1 that question is never produced (Evidence). A known key of another type gives ssh's changed-key refusal, which vr-ide already shows as "host key changed" with the `ssh-keygen -R` hint (SEC-S2-18). Building a class, a Fail variant and en/vi texts for a prompt ssh does not send would be dead code (BASE-56); left as a leader decision (see hand-off). The existing tests that pin this shape to `Other` (refused) stay, and the new 10.2 DNS test adds the different-type form → Other.

## Files changed
- crates/vr-ide/src/ssh_conn/askpass.rs — `HOST_KEY_DNS_NO_MATCH` constant; the optional DNS line is one of the two exact constants; doc comment.
- crates/vr-ide/src/ssh_conn/askpass_tests.rs — `the_host_key_prompt_allows_one_dns_line_only` (renamed from `…_matching_dns_line_only`: both forms accepted once; doubles, mixes, wrong position, case, spacing, CR, suffix → Other); new `the_openssh_10_question_with_verify_host_key_dns_is_recognized` (captured 10.2p1 bytes → HostKey; `(u@h) ` server prefix → Other; other host → Other; different-type form → Other).
- crates/vr-ide/tests/ssh_e2e.rs — `real_sshd_unknown_host_key_asks_with_verify_host_key_dns` (real sshd, client config + `VerifyHostKeyDNS yes`, Connect → host key dialog with the real fingerprint → Accept → connected, key in known_hosts, no master left).

Fix round 1 (D-SSH2-79):
- crates/vr-remote/Cargo.toml — rustix feature `event` (poll). Not a new dependency: rustix 1.1.6 is already in Cargo.lock with `event` on through vr-term/vr-ide/vr-server; Cargo.lock unchanged (BASE-8).
- crates/vr-remote/src/ssh/process.rs — stderr read end kept in `Shared` (non-blocking); reader thread polls outside the lock and drains under the tail lock; `StderrNow` / `Proc::stderr_now` read the pipe themselves under the same lock; inline unit test.
- crates/vr-remote/src/ssh/master.rs — `SSHFP_UPDATE_LINE`, `host_key_dns_mismatch`, `MasterExit::HostKeyDnsMismatch` in `classify_exit`, `Master::stderr_now`.
- crates/vr-remote/src/remote.rs — `LoginStop::HostKeyDnsMismatch`; src/supervisor.rs — `restart_reason` arm + test assert.
- crates/vr-remote/tests/master.rs — `master_sshfp_mismatch_is_read_from_ssh_s_own_lines`, `process_stderr_now_holds_everything_written_before_a_later_signal`.
- crates/vr-ide/src/ssh_conn/attempt.rs — `StderrNow` alias, `MasterHandle::stderr_now`, `Msg::Spawned.stderr`, `fail_of` arm.
- crates/vr-ide/src/ssh_conn/registry.rs — `Attempt.stderr`; `on_question` refuses an AskHostKey whose master stderr holds ssh's SSHFP/changed-key warning → `Fail::HostKeyDnsMismatch`; `outcome` treats it as blocking.
- crates/vr-ide/src/ssh_conn/connector.rs — a restart ended as `HostKeyDnsMismatch` keeps that stop over the answers' verdict.
- crates/vr-ide/src/ssh_conn/{model.rs, lifecycle.rs, actions.rs}, commands/{ssh_form.rs, explorer_ssh.rs, ssh_dialogs.rs} — `Fail::HostKeyDnsMismatch` and its texts (Details, Connect; no notice; no ssh-keygen hint).
- crates/vr-ide/src/i18n/ssh/{en,vi}_form.toml `st_hk_dns_mismatch`, {en,vi}_explorer.toml `row_hk_dns_mismatch`, `row_hk_dns_mismatch_short`, {en,vi}_dialogs.toml `hk_dns_body`.
- Tests: ssh_conn/attempt_tests.rs (2), ssh_conn/lifecycle_tests.rs (1 + table row), ssh_dialogs_tests.rs (1 + snapshot row), ssh_form_tests.rs (list), explorer_tests.rs (s1_i row), tests/ssh_e2e.rs (real-sshd SSHFP case + `SSHFP_SHIM`, `ssh_with_sshfp`).
- Snapshot goldens: NEW `src/snapshots/vr_ide__ssh_dialogs_tests__s5_details_host_key_dns_mismatch_{en,vi}_80x24.snap`; CHANGED `src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_{en,vi}_{80x24,160x48}.snap` (the last chunk of s1_i gains the row `c2-host-key-dns-mismatch` / `SSHFP mismatch`; 2 lines each). Contents read after the run (Evidence).

Fix round 2 (diff vs 48b117f):
- crates/vr-remote/src/ssh/master.rs — `classify_exit`: before ssh's refusal line the last warning line decides (SSHFP line → `HostKeyDnsMismatch`, changed-key line → `HostKeyChanged`); docs of `MasterExit::HostKeyChanged`, `MasterExit::HostKeyDnsMismatch`, `classify_exit`.
- crates/vr-remote/tests/master.rs — combined SSHFP + changed-key case in `master_sshfp_mismatch_is_read_from_ssh_s_own_lines`.
- crates/vr-ide/src/ssh_conn/model.rs — `Fail::HostKeyDnsMismatch` comment.
- crates/vr-ide/src/ssh_conn/actions.rs — `state_changed`: `Fail::HostKeyDnsMismatch => Note::HostKeyDnsMismatch`.
- crates/vr-ide/src/commands/ssh_dialogs.rs — `Note::HostKeyDnsMismatch`, `note_text` arm (Warning, `ssh_conn.hkd_notice`).
- crates/vr-ide/src/commands/explorer_ssh.rs — the SSHFP row drawn with `detail_class`.
- crates/vr-ide/src/i18n/ssh/{en,vi}_dialogs.toml — `hkd_notice`; {en,vi}_explorer.toml — `row_hk_dns_mismatch` = `SSHFP mismatch` / `SSHFP không khớp`, `row_hk_dns_mismatch_short` removed.
- Tests: crates/vr-ide/src/ssh_conn/actions_tests.rs `an_sshfp_mismatch_is_told_once_as_a_warning`; crates/vr-ide/src/ssh_dialogs_tests.rs (every_note, spec text, notice asserts in `sshfp_mismatch_details_never_hint_ssh_keygen`); crates/vr-ide/src/explorer_tests.rs `status_text_shrinks_long_mid_short`; crates/vr-ide/tests/ssh_e2e.rs third part of `real_sshd_sshfp_mismatch_is_refused_without_a_dialog`.
- Goldens (regenerated once, read by eye): CHANGED `src/snapshots/vr_ide__explorer_tests__ssh_snapshots__ssh_s1i_host_key_check_failed_{en,vi}_160x48.snap` (row `SSHFP mismatch · Details` / `SSHFP không khớp · Chi tiết`), `src/snapshots/vr_ide__ssh_dialogs_tests__s10_notices_{en,vi}_80.snap` (one new notice block each). The two `_80x24` s1i goldens are unchanged: at 17 cells the bare row text is drawn, as before.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| exact-line host key parser | askpass.rs `host_key_question` | extended in place (one more constant in the existing match), no new parser |
| real-ssh prompt capture | FR-OSSH10 probe (`qa-artifacts/FR-OSSH10/probe/`) | reused its sshd_config shape and askpass logger; own copy under qa-artifacts/FR-OSSH10b/probe |
| real-sshd e2e | tests/ssh_e2e.rs `real_sshd_unknown_host_key_asks_and_changed_key_blocks`, vr-remote tests/common `RealSshd` | reused World/RealSshd; the option appended to the server's own client `ssh_config` in the test, common helper unchanged |
| capabilities.md | `grep -n -i "host key\|askpass" capabilities.md` | nothing new to add (no reusable unit built) |

## Failure cases
- classifier widened by substring/regex: test askpass_tests.rs::the_host_key_prompt_allows_one_dns_line_only (case, spacing, CR, suffix, prefix variants → Other); code is `matches!` on two `&str` constants of the whole line.
- remote text classed HostKey: test askpass_tests.rs::the_openssh_10_question_with_verify_host_key_dns_is_recognized (`(u@h) ` keyboard-interactive prefix → Other; other host → Other); kbd auth also off by argv (unchanged).
- different-key-type case accidentally accepted: test askpass_tests.rs::the_openssh_10_question_with_verify_host_key_dns_is_recognized (new-type + DNS form → Other) and existing the_host_key_prompt_allows_one_dns_line_only (9.x different-type forms → Other).
- i18n key in one language only: n-a: no i18n key added (part (2) not built, see Deviations).
- DNS line twice or both forms: test the_host_key_prompt_allows_one_dns_line_only (`[dns,dns]`, `[no_dns,no_dns]`, `[dns,no_dns]`, `[no_dns,dns]` → Other).
- ownership / fail closed / size / time limits (server list): n-a: no new entry path; the classifier still returns Other for any non-exact text, and Grants::decide is unchanged.
- files and shared data: n-a: vr-ide writes no known_hosts (ssh does); e2e asserts the key landed only after Accept.

Fix round 1:
- race (warning arrives after the question is classified, fail open): test crates/vr-remote/src/ssh/process.rs::process_stderr_now_reads_the_pipe_itself (no reader thread: the read alone returns what the pipe holds) + tests/master.rs::process_stderr_now_holds_everything_written_before_a_later_signal (50 rounds, real child, no sleep); both red under the mutation "copy the tail without draining" (Evidence). By construction bytes leave the pipe only under the tail lock.
- refusal decided from server text: test tests/master.rs::master_sshfp_mismatch_is_read_from_ssh_s_own_lines (prefixed / suffixed lines → false; SSHFP line after the refusal or after server-introduced text → not HostKeyDnsMismatch). Residual documented in Design revision (a jump host banner can only turn a dialog into a refusal).
- non-blocking pipe drops / duplicates bytes or busy-loops: process_stderr_now_reads_the_pipe_itself (exact bytes in order across reads, tail bound, EOF sets done) + the 50-round test (`ends_with("line 39\n")`, all lines once) + the whole vr-remote lib/master suites (stderr tails of every existing exit class unchanged); loop analysis in New states.
- i18n in one language only: test ssh_dialogs_tests.rs::sshfp_mismatch_details_never_hint_ssh_keygen (en + vi), ssh_form_tests.rs::every_failure_has_a_fixed_text (en + vi, no raw key), snapshots en + vi; `--lib i18n` key parity suite.
- Details must not mention ssh-keygen -R: test sshfp_mismatch_details_never_hint_ssh_keygen (no `ssh-keygen`, no `known_hosts`, Close only, clipboard empty).
- no record → dialog: test attempt_tests.rs::host_key_question_without_ssh_s_warning_opens_the_dialog + e2e second half of real_sshd_sshfp_mismatch_is_refused_without_a_dialog (resolver says no record → dialog with the real fingerprint, Cancel → known_hosts empty).
- mismatch → refused, own reason, no dialog: attempt_tests.rs::host_key_question_after_ssh_s_sshfp_mismatch_warning_is_refused (exit HostKeyFailed and HostKeyDnsMismatch), e2e first half (real ssh 10.2p1 + resolver stub with a non-matching record).
- reconnect path: lifecycle_tests.rs::a_restart_ended_by_an_sshfp_mismatch_stops_with_that_reason + state_of table row; automatic connect: second half of host_key_question_without_ssh_s_warning_opens_the_dialog (automation stopped).
- snapshot goldens changed without listing them: listed under Files changed.

- step 5: green: lib ssh_conn:: / ssh_dialogs / i18n, both real-sshd host-key e2e cases, guard; probe sshd stopped by its pid file, throwaway keys deleted.

## New states (round 1)
- stderr reader thread (vr-remote process.rs), now poll + non-blocking drain: child exits / stderr ends → `read` 0 under the lock → `done`, notify, thread ends (`stderr_tail()` waits as before); another holder drained first → EAGAIN → back to `poll`, which blocks while the pipe is empty (no busy loop; POLLHUP only after EOF, which ends the loop); EINTR retried; any other poll/read error → `done` (no spin). A grandchild holding the write end keeps the thread in `poll` exactly as the old blocking read did. Pipe full while nobody reads: impossible, the thread drains on every POLLIN.
- `StderrNow` handle (vr-remote) / `Attempt.stderr` (vr-ide): reads under the tail lock, never blocks (non-blocking fd), at most one 16 KiB tail copy per host-key question; holds the read end open until the attempt drops it (closed with the last `Arc<Shared>`). Cancel / stop: the attempt is dropped with its handle; a question after the master exited reads the tail (EOF → done). A second question: decided by Grants as before (a mismatch already refused the first and set the verdict). Quit: nothing persisted.
- Restart answers (connector.rs): no new state; only the end's precedence changed.

## Self-review
- Diff is 3 files: one constant + one match arm in askpass.rs, tests, one e2e case. No new class, Fail variant, i18n key or UI text (part (2) not built, see Deviations).
- SEC-S2-16: the DNS line is matched only as the whole line against two `&'static str` constants, only in the position after the fingerprint line, at most once; any other text stays `Other` → refused. The line carries no server bytes (ssh's own `"%s host key fingerprint found in DNS."`), the dialog still shows only the saved host/port and the strictly parsed fingerprint (SEC-S2-17 unchanged), Grants::decide unchanged.
- The different-key-type form stays `Other` (refused); pinned by tests for the 9.x and 10.x layouts.
- The e2e case edits only the RealSshd's own temp client `ssh_config` (`Host *` block, appended indented line); numeric 127.0.0.1 means ssh does no DNS lookup. Real ~/.ssh untouched.
- Comments: describe the accepted forms and where the bytes come from; no history.

## Evidence
### Probe (OpenSSH_10.2p1 Ubuntu-2ubuntu3.8), `probe/log.txt`
VerifyHostKeyDNS=yes, empty own known_hosts, numeric host (ssh skips the DNS lookup for a numeric name, so no outward query; the line is still printed because the option is set):
```
The authenticity of host '[127.0.0.1]:50423 ([127.0.0.1]:50423)' can't be established.\n
ED25519 key fingerprint is: SHA256:NaRhD0+lzWW+ytpIhAdeogi7aoaHK9uJl7uGN3KB6mE\n
No matching host key fingerprint found in DNS.\n
This key is not known by any other names.\n
Are you sure you want to continue connecting (yes/no/[fingerprint])? 
--- SSH_ASKPASS_PROMPT=<unset>
```
VerifyHostKeyDNS=ask: `cmp od1.txt od2.txt` → "dns-yes and dns-ask prompts identical". Askpass `no` → `Host key verification failed.` exit 255, own known_hosts 0 bytes after.

Different key type known (own known_hosts holds an RSA key for `[127.0.0.1]:50423`, server has only ED25519), with and without VerifyHostKeyDNS, and again with the server offering an ED25519 host certificate (no CA line known): askpass is never called; ssh exits 255 with
```
@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @
Offending RSA key in .../probe/kh_other_type:1
Host key for [127.0.0.1]:50423 has changed and you have requested strict checking.
Host key verification failed.
```
Source (openssh-portable tags V_8_4_P1, V_9_6_P1, V_10_2_P1, hostfile.c `check_hostkeys_by_key_or_type`): for a plain offered key there is no type filter; any known MRK_NONE entry that is not `sshkey_equal` sets `end_return = HOST_CHANGED`. `show_other_keys` (sshconnect.c, the only producer of `but keys of different type are already known for this host.`) runs only under `case HOST_NEW`, which needs no MRK_NONE entry for the host, while it looks only at MRK_NONE entries; a host certificate with no CA is downgraded to the plain key (`fail:` → `goto retry`) and lands in HOST_CHANGED. So on 8.4 – 10.2 that question is not produced; the state ends in SEC-S2-18's changed-key path (exit 255 + `REMOTE HOST IDENTIFICATION HAS CHANGED`), which vr-ide already classes as `HostKeyChanged` with the `ssh-keygen -R` hint.

### Red (before code)
`cargo test -p vr-ide --lib ssh_conn::askpass`:
```
test ssh_conn::askpass::tests::the_host_key_prompt_allows_one_dns_line_only ... FAILED
test ssh_conn::askpass::tests::the_openssh_10_question_with_verify_host_key_dns_is_recognized ... FAILED
  left: Other
 right: HostKey { key_type: "ED25519", fingerprint: "SHA256:YcNn…" }
test result: FAILED. 49 passed; 2 failed; 0 ignored; 0 measured; 2114 filtered out
```
e2e red by mutation (match arm reverted to `Some(HOST_KEY_DNS_MATCH)`, file copied to `qa-artifacts/FR-OSSH10b/askpass.rs.green`, restored with `cp`, `cmp` → identical):
```
test real_sshd_unknown_host_key_asks_with_verify_host_key_dns ... FAILED
timed out waiting for the host key question; states [("srv-dns", Failed { fail: NeedsInput { jump: false }, details: Some("Host key verification failed.") })]; dialog None
```
(that is the AC-4 defect: the row said "server asked for input").

### Green (`qa-artifacts/FR-OSSH10b/green.log`, CARGO_TARGET_DIR there, via run-heavy.sh)
```
cargo test -p vr-ide --lib ssh_conn::   test result: ok. 317 passed; 0 failed; 2 ignored; 1846 filtered out
cargo test -p vr-ide --lib ssh_dialogs  test result: ok. 51 passed; 0 failed; 0 ignored
cargo test -p vr-ide --lib i18n         test result: ok. 34 passed; 0 failed; 0 ignored
cargo test -p vr-ide --test ssh_e2e real_sshd_unknown_host_key
  test real_sshd_unknown_host_key_asks_with_verify_host_key_dns ... ok
  test real_sshd_unknown_host_key_asks_and_changed_key_blocks ... ok
  test result: ok. 2 passed; 0 failed
guard: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings → exit 0 (Finished `dev` profile)
```
The 2 ignored in ssh_conn:: are existing `#[ignore]` tests, not touched.

### Fix round 1 evidence (logs in qa-artifacts/FR-OSSH10b/, all via run-heavy.sh, CARGO_TARGET_DIR there)
Red, vr-remote (`r1_red_remote.log`, before code): `unresolved import vr_remote::ssh::master::host_key_dns_mismatch`, `no variant … HostKeyDnsMismatch … MasterExit`, `no method named stderr_now … Proc` → `could not compile`.
Race red by mutation (`r1_race_mutation.log`; `Shared::now` changed to copy the tail without draining; copy process.rs.green, restored with cp, `cmp` identical):
```
test ssh::process::tests::process_stderr_now_reads_the_pipe_itself ... FAILED
  left: []   right: [119, 97, 114, 110, 105, 110, 103, 13, 10]
test process_stderr_now_holds_everything_written_before_a_later_signal ... FAILED
  round 0: ""
```
(round 0 already lost the race: the reader thread had not read the 40 lines when the child's later signal was seen; that panic left the test's `sleep 30` child, which run-heavy stopped — the test now kills the child before asserting.)
Red, vr-ide stage A (`r1_red_ide.log`, Fail variant and plumbing in, no registry check, no connector precedence):
```
test ssh_conn::attempt::tests::host_key_question_after_ssh_s_sshfp_mismatch_warning_is_refused ... FAILED   (timed out waiting for the refusal: the dialog opened)
test ssh_conn::lifecycle::tests::a_restart_ended_by_an_sshfp_mismatch_stops_with_that_reason ... FAILED
  left: Err(Login(HostKeyUnknown))  right: Err(Login(HostKeyDnsMismatch))
test result: FAILED. 2 passed; 2 failed
```
e2e red by mutation (`r1_e2e_mutation.log`; registry check forced false; copy registry.rs.green, restored with cp, `cmp` identical) — the reviewer's defect on real OpenSSH 10.2p1 with a non-matching SSHFP record:
```
test real_sshd_sshfp_mismatch_is_refused_without_a_dialog ... FAILED
a mismatch never asks: Some("First connection to srv-sshfp: localhost, port 41027. Check that the server's fingerprint is: … ED25519 SHA256:WkZl…")
```
Green (`green_r1.out`, `g_*.log`):
```
cargo test -p vr-remote --lib                      ok. 108 passed; 0 failed
cargo test -p vr-remote --test master              ok. 39 passed; 0 failed
cargo test -p vr-ide --lib snapshot_details_every_class s1_i_error_states (INSTA_UPDATE=always)  ok. 2 passed
cargo test -p vr-ide --lib ssh_conn::              ok. 320 passed; 0 failed; 2 ignored   (g_ide_sshconn2.log, after dropping a wrong automation assert on a user-started attempt)
cargo test -p vr-ide --lib ssh_dialogs             ok. 52 passed; 0 failed
cargo test -p vr-ide --lib ssh_form                ok. 35 passed; 0 failed
cargo test -p vr-ide --lib i18n                    ok. 34 passed; 0 failed
cargo test -p vr-ide --lib explorer                ok. 197 passed; 0 failed
cargo test -p vr-ide --test ssh_e2e -- real_sshd_unknown_host_key real_sshd_sshfp
  real_sshd_sshfp_mismatch_is_refused_without_a_dialog ... ok
  real_sshd_unknown_host_key_asks_and_changed_key_blocks ... ok
  real_sshd_unknown_host_key_asks_with_verify_host_key_dns ... ok   → ok. 3 passed
guard: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings → exit 0 (Finished `dev` profile)
```
Snapshots read: `s5_details_host_key_dns_mismatch_en_80x24` title "web-prod: host key does not match its SSHFP record in DNS", body "The host key host.example sent does not match the SSHFP record published for it in DNS. … vr-ide does not connect. Check the key's fingerprint with the server's administrator over another channel; if the server's key really changed, update its SSHFP record in DNS, then connect again.", `ssh said:` line, [Close] only; `_vi_` the Vietnamese text, [Đóng]. `ssh_s1i_host_key_check_failed_*`: blank rows replaced by `▸ ! c2-ho… deploy@…` / `SSHFP mismatch` (2 lines each). No `.snap.new` left. No process left (pgrep for the test temp dirs empty).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-4 | pass | VerifyHostKeyDNS yes/ask question → HostKey (unit, captured 10.2p1 bytes) and the real-sshd dialog with the real fingerprint, Accept → connected; r1: no SSHFP record or match still opens the dialog (attempt test `host_key_question_without_ssh_s_warning_opens_the_dialog`, second half of the real-sshd SSHFP e2e, g_ide_sshconn2.log 320 passed); SSHFP mismatch refused with `Fail::HostKeyDnsMismatch`, no dialog (attempt, lifecycle, e2e); r2: a CHANGED known_hosts key stays a changed key (F6 notice + `ssh-keygen -R` hint) when ssh also printed its SSHFP block: tests/master.rs combined case from the live 10.2p1 capture (probe/cases/combined-{yes,ask}.*) and the real-sshd e2e third part, both red on 48b117f (r2_red_remote.log, r2_red_e2e.log), green (g2_remote_master.log 39 passed, g2_e2e.log 3 passed); SSHFP-only stays HostKeyDnsMismatch (same test, e2e first part) |
| BASE-1 | pass | askpass.rs classifier + its tests + one e2e case; part (2) not built (premise false, see Deviations); r1: D-SSH2-79 findings only; r2: the three review findings only (classify order + comments, `hkd_notice` per D-SSH2-82, row text) |
| BASE-3 | pass | unit red seen before code; e2e red by mutation (Evidence); r1: red logs r1_red_remote.log, r1_race_mutation.log, r1_red_ide.log (2 tests FAILED), r1_e2e_mutation.log; green g_remote_*, g_ide_*, g_e2e, g_snaps logs (first g_ide_sshconn.log had 1 failure, fixed; g_ide_sshconn2.log 320 passed 0 failed); r2: every new test red before its code (r2_red_remote.log 1 FAILED, r2_red_ide.log 2 FAILED, r2_red_e2e.log 1 FAILED), green g2_* logs (g2_ide2.log 639 passed) |
| BASE-4 | pass | trimmed real output in Evidence; probe log in qa-artifacts/FR-OSSH10b/probe/log.txt; r2: trimmed output in Fix round 2 evidence, probe cases/combined-* |
| BASE-5 | pass | every cargo build/test/clippy through run-heavy.sh; r2: same (red_r2.sh, green_r2.sh, green_r2b.sh) |
| BASE-6 | pass | comments name the accepted forms and their source, no history; r1: one trap comment in process.rs `drain`, one in registry.rs AskHostKey arm; r2: model.rs `Fail::HostKeyDnsMismatch` comment corrected, MasterExit docs updated, one trap comment in classify_exit (ssh's block order); no history |
| BASE-11 | pass | no stash/checkout/clean; `dist` symlink untouched; r2: same; only my own `.snap.new` removed with rm |
| BASE-14 | pass | long runs in background tasks, read once on notification, no polling; r2: red, green and regen runs as background tasks, each read once |
| BASE-15 | pass | stopped only the probe sshd I started, by its own pid file; no TaskStop needed; r2: same for the combined probe (port 50423 free after) |
| BASE-16 | pass | ## Reuse table; r1: reused RealSshd wrapper/World, classify_exit line model, MasterHandle trait; r2: reused `detail_class` for the row, the `hkc_notice` path (Note + `state_changed` seen-once), `SSHFP_SHIM`/`ssh_with_sshfp` and `common::keygen` in the e2e, the round-1 probe shim |
| BASE-19 | pass | notes created before the first change, progress line per step; r1: notes per step with times from `date`, HANDOVER 09:23Z, completed by the next agent; r2: `## Fix round 2` progress lines r2 step 0..5, state brought up to date on the coordinator's request |
| BASE-8 | pass | r1: rustix `event` feature only, crate already in the lock, Cargo.lock unchanged; r2: no dependency change |
| BASE-21 | pass | throwaway host/CA/RSA keys deleted after the probe; no secret in notes; r2: probe host key and other key deleted |
| BASE-24 | pass | nothing staged or committed; r2: same |
| BASE-25 | pass | profile guard run exactly as written, exit 0; r2: exit 0 (g2_guard.log) |
| BASE-34 | pass | no step denied; source read from the official openssh-portable repository; r2: no step denied |
| BASE-38 | pass | rustfmt --edition 2024 only on the 3 changed .rs files; r1: rustfmt --edition 2024 on the changed .rs files only; r2: rustfmt --edition 2024 on the 10 changed .rs files only |
| BASE-51 | pass | mutation copy askpass.rs.green, restored with cp, cmp identical; r1: process.rs.green, registry.rs.green restored with cp, cmp identical; r2: no mutation or debug line needed: every new test was red before its code |
| BASE-54 | pass | target, logs, probe only under qa-artifacts/FR-OSSH10b/; r2: scripts, logs and probe cases there too |
| BASE-56 | pass | one constant + one match arm; no class for a prompt ssh never sends; r1: no PromptClass/Refusal variants, check only where a dialog would open, reconnect uses the exit class; r2: one `rev().find` + match in classify_exit, one Note arm, the row reuses `detail_class` and drops a key |
| BASE-20 | pass | r2: `row_hk_dns_mismatch_short` removed from en/vi; `git grep row_hk_dns_mismatch_short` → 0 hits (its only use was explorer_ssh.rs) |
| COST-5 | pass | nothing left running: probe sshd stopped (port free), e2e sshd and masters dropped by the harness, no `/tmp/e2s-*` left |
| COST-8 | pass | Edit tool for code; one perl -pi for the mutation only; r2: Edit tool for code; perl -pi only on the notes |
| COST-26 | pass | related lib filters + two host-key e2e cases only; r1: vr-remote lib + master, vr-ide ssh_conn::, ssh_dialogs, ssh_form, i18n, explorer, two real_sshd e2e; r2: vr-remote lib + master, vr-ide lib ssh_conn:: ssh_dialogs ssh_form i18n explorer, three real_sshd host-key e2e cases |
| USER-13 "vr-ide code is the primary decision maker: every decision code can make deterministically is made by code." | pass | classification stays fully in code (exact constants); no model judgement; r1: refusal decided by code from ssh's own lines; r2: the class is chosen by code from the order of ssh's own lines; the notice by the existing state mapping |
| USER-21 "code, tests, i18n, notes never name the user's other projects, hosts, accounts or company; neutral placeholders (host.example, example.com) only." | pass | placeholders only (h, 192.0.2.10, 127.0.0.1, srv-dns, host.example style); no real host or account; r1: placeholders only (host.example, localhost, 127.0.0.1, srv-sshfp, 192.0.2.10); r2: placeholders `/home/user/.ssh/known_hosts`, `[host.example]:2222`, localhost, web-prod, host.example |

n-a: BASE-2 (no API contract changed) · BASE-7 (no commit) · BASE-22 (no new config/env name) · BASE-23 (one entry path: askpass → classify, unchanged)

Threat model:
- SEC-S2-16 pass — second exact constant `HOST_KEY_DNS_NO_MATCH` beside `HOST_KEY_DNS_MATCH`, whole-line `matches!` in the one position after the fingerprint line, at most once; no substring or regex. Server-prefixed `(u@h) ` text, another host, near-miss forms and ssh's different-type form → Other (tests). Grants::decide unchanged. Round 1: `host_key_dns_mismatch` matches only ssh exact SSHFP or changed-key line and only ever refuses (fail closed); askpass.rs and Grants::decide unchanged; jump-banner residual accepted (D-SSH2-81). Round 2: classify_exit still reads only ssh's own lines (before SERVER_TEXT, none from a cut tail) and only chooses between two blocking classes; the question-time refusal is unchanged and still matches the combined stderr (test); no remote text is classed as trusted.

## Fix round 1
Findings: [major] SSHFP mismatch reaches the first-connection dialog (D-SSH2-79: refuse with its own reason and hint); [minor] probe stderr/exit per different-type case not saved.
- r1 step 0: read review_FR-OSSH10b.md, D-SSH2-78/79; traced stderr: vr-remote process.rs drains master stderr on a thread with blocking read into a 16 KiB tail; `stderr_tail()` waits up to 2 s for EOF (unusable mid-attempt); registry/connector get questions with no stderr access.
- r1 step 2 (09:08Z, after handover; fresh agent, tools: Bash, Read, Edit, Write, Skill, Agent, ToolSearch, claude-artifacts MCP unused): read notes, review, threat model SEC-S2-16/18, D-SSH2-64/78/79, process.rs, master.rs, registry/connector/lifecycle/attempt, UI sites. Design simplified (see "Design revision" below).
- r1 step 3 (~09:00Z): vr-remote red (compile: no `host_key_dns_mismatch`, `MasterExit::HostKeyDnsMismatch`, `stderr_now`), then code: process.rs non-blocking stderr drained under the tail lock + `StderrNow`, master.rs SSHFP line/classify/`stderr_now`, remote.rs + supervisor.rs `LoginStop::HostKeyDnsMismatch`, Cargo.toml rustix `event` (Cargo.lock unchanged). Green on the two tests; race red by mutation (`now()` copying the tail without draining): unit test and the 50-round child test both FAILED, restored with cp, cmp identical (Evidence).
- r1 step 4 (09:15Z): vr-ide tests written (attempt_tests ×2, lifecycle_tests ×1 + state table row, ssh_dialogs_tests ×1 + details snapshot row, ssh_form_tests list, explorer_tests s1_i row, ssh_e2e real-sshd SSHFP case); stage A code (Fail variant, plumbing of `StderrNow` through `Msg::Spawned`, UI/i18n sites) without the registry check or the connector precedence, to see the behavioral red.
- r1 step 5 (09:16Z+): stage A red seen (log r1_red_ide.log): `host_key_question_after_ssh_s_sshfp_mismatch_warning_is_refused` FAILED (timed out waiting for the refusal: the dialog opened), `a_restart_ended_by_an_sshfp_mismatch_stops_with_that_reason` FAILED (left `Err(Login(HostKeyUnknown))`, right `Err(Login(HostKeyDnsMismatch))`); the dialog test and the no-warning test ok. Stage B written (registry AskHostKey check, connector precedence), rustfmt on the changed .rs files; green runs started in the background: `qa-artifacts/FR-OSSH10b/green_r1.sh` → `green_r1.out` + `g_<name>.log` (snapshots with INSTA_UPDATE=always only in the `snaps` run).
- r1 step 1: probe extended with a test-only LD_PRELOAD resolver stub (`probe/sshfp_shim.c`, answers ssh's res_query for type 44 with one SSHFP record from env; no network, machine resolver config untouched), host `localhost` (non-numeric, so ssh queries SSHFP). Captured live on 10.2p1: mismatch / match / no record, VerifyHostKeyDNS yes and ask. Per-case stderr, exit and askpass prompt saved in `probe/cases/` (minor finding: different-type cases newtype, newtype-dns, newtype-cert, newtype-cert-dns saved there too).

### Captured mismatch evidence (OpenSSH_10.2p1, `probe/cases/`)
- `sshfp-mismatch.stderr` (LogLevel=ERROR, `cat -A`): `@@@…@^M$`, `@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @^M$`, `@@@…@^M$`, `IT IS POSSIBLE THAT SOMEONE IS DOING SOMETHING NASTY!^M$`, `Someone could be eavesdropping on you right now (man-in-the-middle attack)!^M$`, `It is also possible that a host key has just been changed.^M$`, `The fingerprint for the ED25519 key sent by the remote host is$` (bare LF: ssh's own `\n` inside the format), `SHA256:<43>.^M$`, `Please contact your system administrator.^M$`, `Update the SSHFP RR in DNS with the new host key to get rid of this message.^M$`, then after the askpass `no`: `Host key verification failed.^M$`; exit 255.
- `sshfp-none.stderr` and `sshfp-match.stderr`: only `Host key verification failed.^M$` (after the `no`).
- `cmp cases/sshfp-mismatch.prompt cases/sshfp-none.prompt` → identical askpass bytes (question with `No matching host key fingerprint found in DNS.`); `sshfp-mismatch-ask.prompt` the same; `sshfp-match.prompt` has `Matching host key fingerprint found in DNS.` (the Matching form, now captured live too).
- Different-type cases (minor finding): `newtype`, `newtype-dns`, `newtype-cert`, `newtype-cert-dns` → `.exit` 255, 0 askpass calls, stderr has `REMOTE HOST IDENTIFICATION HAS CHANGED`, `Offending RSA key`, `Host key … has changed and you have requested strict checking.`, `Host key verification failed.`
- Probe sshd stopped (pid file), throwaway keys deleted; `probe/sshfp_shim.c` + `.so` kept (test-only stub, reused for the e2e).
- Ordering: ssh writes the warning with write(2) (log.c do_log) in `verify_host_key` before `check_host_key` forks askpass, so the bytes are in the stderr pipe before the question exists; vr-ide's reader may not have read them yet → fix reads the pipe under the tail lock at question time (below).

### Design (chosen, reviewer option (a) made race-free)
1. vr-remote `src/ssh/process.rs`: stderr pipe set O_NONBLOCK; reader thread = `poll(IN)` then, under the `tail` lock, read until EAGAIN/EOF (bytes leave the pipe only under that lock). New cloneable handle `StderrNow` (`Arc<Shared>`) with `read()` = lock tail, drain the pipe the same way, return the buffer; `Proc::stderr_now()`; `Shared` keeps the stderr fd (`Option<OwnedFd>`). vr-remote Cargo.toml rustix gets feature `event` (already in the lock through vr-term/vr-ide; no new crate).
2. vr-remote `src/ssh/master.rs`: const `SSHFP_UPDATE_LINE = "Update the SSHFP RR in DNS with the new host key to get rid of this message."`; `pub fn host_key_dns_mismatch(stderr: &[u8]) -> bool` = some line (trailing `\r` trimmed) equals SSHFP_UPDATE_LINE or starts with `CHANGED_KEY_LINE` (only ever leads to a refusal); `MasterExit::HostKeyDnsMismatch` in `classify_exit` when ssh's own lines before the refusal line hold SSHFP_UPDATE_LINE (checked before HostKeyChanged); `Master::stderr_now() -> StderrNow`.
3. vr-remote `src/remote.rs` `LoginStop::HostKeyDnsMismatch`; `src/supervisor.rs` `restart_reason`: MasterExit::HostKeyDnsMismatch → Login(LoginStop::HostKeyDnsMismatch).
4. vr-ide `ssh_conn/attempt.rs`: `pub type StderrNow = Arc<dyn Fn() -> Vec<u8> + Send + Sync>`; `MasterHandle::stderr_now(&self) -> StderrNow` default `Arc::new(Vec::new)` (fakes unchanged), real Master impl wraps vr-remote's; `Msg::Spawned` gains `stderr: StderrNow`; `fail_of`: MasterExit::HostKeyDnsMismatch → Fail::HostKeyDnsMismatch.
5. vr-ide `ssh_conn/askpass.rs`: `PromptClass::HostKeyDnsMismatch`, `Refusal::HostKeyDnsMismatch`, `Grants::decide` maps it (always refused); helper `pub fn after_ssh_warning(class: PromptClass, stderr: impl FnOnce() -> Vec<u8>) -> PromptClass` (HostKey + `host_key_dns_mismatch(stderr())` → HostKeyDnsMismatch, else unchanged; stderr read only for HostKey).
6. vr-ide `ssh_conn/registry.rs`: store `stderr` from Spawned on Attempt; `on_question` applies `after_ssh_warning` before `grants.decide`; Refusal::HostKeyDnsMismatch → `set_verdict(Fail::HostKeyDnsMismatch)`. `ssh_conn/connector.rs`: `spawned` keeps `m.stderr_now()` for the answer thread; `answer` applies the helper; Refusal → `answers.set(LoginStop::HostKeyDnsMismatch)`. `ssh_conn/lifecycle.rs` login_fail: LoginStop::HostKeyDnsMismatch → Fail::HostKeyDnsMismatch.
7. vr-ide `ssh_conn/model.rs` `Fail::HostKeyDnsMismatch`; compiler-named sites: `commands/ssh_form.rs` fail_text (`ssh_conn.st_hk_dns_mismatch`), `commands/explorer_ssh.rs` plan (Details, Connect, like HostKeyChanged) + rows (`row_hk_dns_mismatch`, `row_hk_dns_mismatch_short`), `ssh_conn/actions.rs` two lists (no notice, `return` arm), `commands/ssh_dialogs.rs` Details body `ssh_conn.hk_dns_body` (no ssh-keygen; says the SSHFP record in DNS does not match the key the server sent, may be interception or an outdated record, vr-ide does not connect, verify the key with the server's administrator out of band or update the SSHFP record). i18n en+vi in `i18n/ssh/{en,vi}_form.toml`, `{en,vi}_explorer.toml`, `{en,vi}_dialogs.toml`.
8. Tests: vr-remote tests/master.rs (written, red pending): `master_sshfp_mismatch_is_read_from_ssh_s_own_lines`, `process_stderr_now_holds_everything_written_before_a_later_signal`. vr-ide (to write): attempt_tests `host_key_question_after_ssh_s_sshfp_mismatch_warning_is_refused` (FakeMaster::stderr_now returns rig.tail; exits HostKeyFailed (verdict path) and HostKeyDnsMismatch (exit path) → Fail::HostKeyDnsMismatch, no AskHostKey, automation stopped); askpass_tests grants case + `after_ssh_warning` (empty stderr → HostKey unchanged); lifecycle_tests restart host-key question with mismatch stderr → LoginStop::HostKeyDnsMismatch (FakeMaster there at lifecycle_tests.rs:156); ssh_dialogs_tests details list + new `s5_details_host_key_dns_mismatch_*` snapshots (INSTA_UPDATE=always for that run only, then read the .snap) and an assert that the body has no `ssh-keygen`; ssh_e2e real-sshd `real_sshd_sshfp_mismatch_is_refused_without_a_dialog` (wrapper `bin/ssh` rewritten to `LD_PRELOAD=<shim> SHIM_SSHFP=<other key's SHA256 hex>`, host `localhost`, `VerifyHostKeyDNS yes`; mismatch → no dialog, Fail::HostKeyDnsMismatch, known_hosts empty; shim built with gcc into the test's temp dir from source text in the test).

### Design revision (r1 step 2, BASE-56)
- No `PromptClass::HostKeyDnsMismatch` / `Refusal::HostKeyDnsMismatch` / `after_ssh_warning` helper: the registry checks `host_key_dns_mismatch(stderr_now())` only where `Grants::decide` returned `AskHostKey` (the one place a dialog would open), refuses and sets `Fail::HostKeyDnsMismatch`. askpass.rs is unchanged in round 1.
- Reconnect (connector.rs): no stderr handle on the answer thread. A restart's host key question is always refused (SEC-S2-19); ssh then exits with its own SSHFP line before `Host key verification failed.`, `classify_exit` gives `HostKeyDnsMismatch` from the full tail after exit (no race), and `restart` lets that stop win over the answers' `HostKeyUnknown` (as the registry's `outcome` lets a blocking exit class win over a verdict).
- Race proof: (1) unit test in process.rs with a pipe and no reader thread: `stderr_now` alone returns bytes written before it (fails if it only copies the tail); (2) the reader thread moves bytes out of the pipe only under the `tail` lock, so any byte written before `stderr_now` takes the lock is either already in the tail or read by `stderr_now`; (3) integration test with a real child, 50 rounds.
- Server text: `host_key_dns_mismatch` has no `SERVER_TEXT` cut: a match only refuses (fail closed); a cut would let a jump host's earlier line hide ssh's real warning (fail open). Residual: a jump host's userauth banner (printed by the ProxyJump ssh on the shared stderr) holding ssh's exact line can turn a first-connection dialog into this refusal — a denial the jump host can cause anyway by dropping the channel; same exposure as `classify_exit`'s changed-key read (SEC-S2-18).

### State of files (fix round 1, base 6402d51) — as of 09:20Z
Done (vr-remote, green on its 2 tests + mutation red recorded):
- crates/vr-remote/src/ssh/process.rs — `Shared.stderr: Option<OwnedFd>` (FIONBIO), `Tail::push`, `Shared::{drain, now, read_stderr}` (poll outside lock, read only under the tail lock), `StderrNow` + `Proc::stderr_now`, inline unit test `process_stderr_now_reads_the_pipe_itself`. Copy of the base in qa-artifacts/FR-OSSH10b/process.rs.base, green copy process.rs.green.
- crates/vr-remote/src/ssh/master.rs — `SSHFP_UPDATE_LINE`, `pub fn host_key_dns_mismatch`, `MasterExit::HostKeyDnsMismatch` (checked before HostKeyChanged in classify_exit), `Master::stderr_now`.
- crates/vr-remote/src/remote.rs `LoginStop::HostKeyDnsMismatch`; src/supervisor.rs restart_reason arm + inline test assert; Cargo.toml rustix `event`.
- crates/vr-remote/tests/master.rs — the two tests (race test spins without sleep, kills the child before asserting).
Done (vr-ide stage A, compile not yet confirmed — red run in background, log qa-artifacts/FR-OSSH10b/r1_red_ide.log):
- ssh_conn/attempt.rs: `pub type StderrNow`, `MasterHandle::stderr_now` (default empty, real Master wraps vr-remote's), `Msg::Spawned.stderr`, fail_of HostKeyDnsMismatch arm.
- ssh_conn/registry.rs: `Attempt.stderr`, set from Spawned; `outcome` blocking = HostKeyChanged | HostKeyDnsMismatch.
- ssh_conn/model.rs `Fail::HostKeyDnsMismatch`; lifecycle.rs login_fail arm; actions.rs two lists; commands/ssh_form.rs fail_text; commands/explorer_ssh.rs plan + status_forms; commands/ssh_dialogs.rs body `hk_dns_body`; i18n/ssh/{en,vi}_{form,explorer,dialogs}.toml (st_hk_dns_mismatch, row_hk_dns_mismatch(_short), hk_dns_body).
- Tests: attempt_tests.rs (FakeMaster::stderr_now from rig.tail; `host_key_question_after_ssh_s_sshfp_mismatch_warning_is_refused`, `host_key_question_without_ssh_s_warning_opens_the_dialog`), lifecycle_tests.rs (`a_restart_ended_by_an_sshfp_mismatch_stops_with_that_reason`, state_of row), ssh_dialogs_tests.rs (`sshfp_mismatch_details_never_hint_ssh_keygen`, snapshot list row `host_key_dns_mismatch`), ssh_form_tests.rs list, explorer_tests.rs s1_i row (changes existing goldens `ssh_s1i_host_key_check_failed_{en,vi}_{80x24,160x48}`: that chunk gains a row), tests/ssh_e2e.rs `real_sshd_sshfp_mismatch_is_refused_without_a_dialog` (SSHFP_SHIM const, `ssh_with_sshfp` rewrites the RealSshd wrapper with LD_PRELOAD, host `localhost`).
HANDOVER at 09:23Z (context limit). ALL CODE AND TESTS DONE AND GREEN; tree compiled and guard-clean after the last edit (no unverified line needed). Stage B items 1–2 done; item 3 done except the notes' `## Rule compliance` table. Evidence, Files changed, Failure cases, New states for round 1 are written.
Left for the next agent (notes only, no code): update `## Rule compliance` rows for round 1 — AC-4 (no record → dialog: attempt test + e2e second half), AC-5/D-SSH2-79 (mismatch blocking, own reason: attempt + lifecycle + e2e), SEC-S2-16 (exact ssh lines only, match only refuses; jump-banner residual in Design revision), BASE-3 (reds in Fix round 1 evidence), BASE-6 (one trap comment in process.rs `drain`, one in registry.rs AskHostKey arm; no history), BASE-8 (rustix `event` feature, already in lock, Cargo.lock unchanged), BASE-16 (reused RealSshd wrapper/World, classify_exit line model, MasterHandle trait), BASE-38 (rustfmt --edition 2024 on the changed .rs files only), BASE-51 (process.rs.green, registry.rs.green restored with cp, cmp identical), BASE-56 (no PromptClass/Refusal variants; check only where a dialog would open; reconnect uses the exit class), COST-26 (related filters listed in evidence), USER-21 (placeholders: host.example, localhost, 127.0.0.1, srv-sshfp, 192.0.2.10), BASE-15/COST-5 (nothing left running; run-heavy stopped one `sleep 30` child left by the mutation run, test fixed). Then run `$TEAM_BIN/rule-checks.sh notes-table $TEAM_WS/04_dev_FR-OSSH10b.md <IDs from the brief>` until `ok`, and report DONE FR-OSSH10b with the file list above. Per-finding replies: [major] fixed; [minor] fixed (probe/cases/ per-case stderr/exit, r1 step 1).
Left (stage B):
1. registry.rs `on_question`, `Decision::AskHostKey` arm: if `a.stderr` is Some and `vr_remote::ssh::master::host_key_dns_mismatch(&stderr())` → `q.reply.refuse()`, `a.set_verdict(Fail::HostKeyDnsMismatch, None)`, return (no event, no busy HostKey). Add a short trap comment (ssh writes the warning before askpass; stderr_now drains the pipe).
2. connector.rs `restart`: `Err(e @ FailReason::Login(LoginStop::HostKeyDnsMismatch)) => Err(e)` before the verdict arm.
3. Green runs, new snapshot goldens (INSTA_UPDATE=always only for ssh_dialogs + explorer runs, then read the new/changed .snap), rustfmt on changed files, clippy, guard, notes Evidence/Files changed/Failure cases/Rule compliance, `rule-checks.sh notes-table`.

### Next command
Read the red log (`grep -E "^error|test result|FAILED|panicked" r1_red_ide.log`): expect attempt test 1 and lifecycle restart test FAILED (dialog opened / HostKeyUnknown), the others ok or compile-clean. Then stage B, then green: vr-remote `--lib` + `--test master`; vr-ide `--lib ssh_conn::`, `--lib ssh_dialogs`, `--lib ssh_form`, `--lib i18n`, `--lib explorer`, `--test ssh_e2e real_sshd_` (unknown_host_key + sshfp), one vr-ide process at a time, all via run-heavy with CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/FR-OSSH10b/target; guard last.
(Round 1 completed after that handover; see Rule compliance and the round-1 evidence above.)

## Fix round 2
Findings (review_FR-OSSH10b.md re-review of 48b117f): [major] combined SSHFP + changed known_hosts key classed HostKeyDnsMismatch (F6 notice and ssh-keygen -R hint lost; model.rs comment wrong); [minor] no warning notice for the SSHFP refusal (D-SSH2-82: `hkd_notice` en+vi); [minor] row text too wide for `· Details`.
Tools available this round: Bash, Read, Edit, Write, Skill, Agent, ToolSearch (deferred: TaskStop, Monitor, SendMessage, ...), SubagentHandback, claude-artifacts MCP (not used).
- r2 step 0 (09:34Z): read notes, re-review, D-SSH2-77..82, UI spec F6 + hkc_notice, master.rs classify_exit, explorer_ssh status_forms, actions.rs state_changed, ssh_dialogs Note/note_text, tests (tests/master.rs SSHFP test, actions_tests told-once, ssh_dialogs_tests S10, explorer_tests widths/s1_i, ssh_e2e SSHFP case). Source order confirmed in review/src/ (8.4 l.1245 → l.1002, 9.6 l.1528 → l.1285, 10.2 l.1551 → l.1307): verify_host_key prints the SSHFP block before check_host_key prints the HOST_CHANGED block.
- r2 step 1 (09:3xZ, between step 0 and step 3): live probe of the combined state on OpenSSH_10.2p1 (`probe/combined.sh`: throwaway sshd 127.0.0.1:50423, own `kh_changed` holding another ED25519 key for `[localhost]:50423`, `sshfp_shim.so` answering a zero-digest record, VerifyHostKeyDNS yes and ask, askpass `no`). Both: exit 255, askpass never called (no `.prompt`), known_hosts unchanged; stderr (`cases/combined-{yes,ask}.stderr`) = SSHFP block (warning + `Update the SSHFP RR …`) then the HOST_CHANGED block (warning again, `Add correct host key in …`, `Offending ED25519 key in …:1`, `  remove with:`, `  ssh-keygen -f '…' -R '[localhost]:50423'`, `Host key for [localhost]:50423 has changed and you have requested strict checking.`, `Host key verification failed.`). sshd stopped (port free), throwaway keys deleted.
- r2 step 2 (09:3xZ): tests written — tests/master.rs combined case (from the captured bytes, placeholders `/home/user/.ssh/known_hosts`, `[host.example]:2222`); ssh_e2e.rs third part of `real_sshd_sshfp_mismatch_is_refused_without_a_dialog`; actions_tests.rs `an_sshfp_mismatch_is_told_once_as_a_warning`; ssh_dialogs_tests.rs (every_note, spec text, notice in the SSHFP Details test); explorer_tests.rs `status_text_shrinks_long_mid_short` en/vi rows. Stage A code (Note variant, note_text arm, `hkd_notice` en/vi) without the actions.rs mapping, the classify_exit change or the row text, for a behavioural red. Red run started in the background (`red_r2.sh` → `r2_red_{remote,ide,e2e}.log`).
- r2 step 3 (09:3xZ): red seen, each for the finding's reason (logs in qa-artifacts/FR-OSSH10b/):
```
r2_red_remote.log  test master_sshfp_mismatch_is_read_from_ssh_s_own_lines ... FAILED
                   panicked at crates/vr-remote/tests/master.rs:1244:5  left: HostKeyDnsMismatch  right: HostKeyChanged
r2_red_ide.log     test ssh_conn::actions::tests::an_sshfp_mismatch_is_told_once_as_a_warning ... FAILED   left: 0  right: 1
                   test explorer_tests::ssh_rows::status_text_shrinks_long_mid_short ... FAILED
                     left: "SSHFP mismatch"  right: "SSHFP mismatch · Details"
                   (ssh_dialogs notice tests ok: the stage-A text exists; the behaviour under test is the mapping)
                   test result: FAILED. 3 passed; 2 failed
r2_red_e2e.log     test real_sshd_sshfp_mismatch_is_refused_without_a_dialog ... FAILED
                   not host key changed: Some(Failed { fail: HostKeyDnsMismatch, details: Some("… Add correct host key in /tmp/e2s-…/known_hosts … Offending ED25519 key in …:1 … Host key for [localhost]:33627 has changed and you have requested strict checking.  Host key verification failed.") })
```
  (the major on real OpenSSH 10.2p1 through vr-ide: the third e2e part.)
- r2 step 4 (09:40Z): green code — master.rs classify_exit (last warning line decides) + docs of `MasterExit::{HostKeyChanged, HostKeyDnsMismatch}` and `classify_exit`; model.rs comment; actions.rs `Fail::HostKeyDnsMismatch => Note::HostKeyDnsMismatch`; explorer_ssh.rs `detail_class` for the row; en/vi explorer row text, `row_hk_dns_mismatch_short` removed (`git grep` → 0 hits). rustfmt --edition 2024 --check on the 10 changed .rs files: one diff in ssh_e2e.rs, formatted, recheck exit 0. Green run in the background (`green_r2.sh` → `green_r2.out`, `g2_*.log`; INSTA_UPDATE=always only for `s1_i_error_states`).

### Design (round 2)
1. classify_exit: the last of ssh's own warning lines before its refusal decides — the SSHFP line last → `HostKeyDnsMismatch`; a changed-key line last (ssh's HOST_CHANGED block follows its SSHFP block) → `HostKeyChanged`; neither → `HostKeyFailed`. Both outcomes stay blocking; nothing else in the classifier moves. `host_key_dns_mismatch` (question time, HOST_NEW only: a changed known_hosts key never asks) unchanged. Doc of `MasterExit::HostKeyDnsMismatch`, `classify_exit` and model.rs `Fail::HostKeyDnsMismatch` corrected.
2. Notice: `Note::HostKeyDnsMismatch` → `ssh_conn.hkd_notice` (Warning, name + host like hkc_notice, no ssh-keygen); actions.rs `state_changed` maps `Fail::HostKeyDnsMismatch` to it (same told-once mechanism).
3. Row: one text `row_hk_dns_mismatch` = `SSHFP mismatch` / `SSHFP không khớp`, drawn with the existing `detail_class` (`… · Details`, then the bare text); `row_hk_dns_mismatch_short` removed (only reference was explorer_ssh.rs).

### Failure cases (round 2)
- classification order (an earlier SSHFP block shadowing the later HOST_CHANGED block): test crates/vr-remote/tests/master.rs::master_sshfp_mismatch_is_read_from_ssh_s_own_lines (combined 10.2p1 stderr → HostKeyChanged; SSHFP-only → HostKeyDnsMismatch; changed-only → HostKeyChanged) + crates/vr-ide/tests/ssh_e2e.rs::real_sshd_sshfp_mismatch_is_refused_without_a_dialog third part (real ssh, known_hosts holds another key, non-matching SSHFP → HostKeyChanged with the `ssh-keygen -R` hint, no dialog, known_hosts untouched).
- fail open on prompt classification: test master.rs::master_sshfp_mismatch_is_read_from_ssh_s_own_lines (combined stderr still matches `host_key_dns_mismatch`, so a question in that state would still be refused; both exit classes blocking); askpass classifier, Grants::decide and the registry check unchanged.
- goldens text width: test crates/vr-ide/src/explorer_tests.rs::status_text_shrinks_long_mid_short (exact en + vi form at 37 and 17 cells) + s1_i_error_states (whole-form check; 2 of the 4 s1i goldens change, the 80x24 pair keeps the bare text) + ssh_dialogs_tests.rs::every_notice_fits_the_notice_rows_at_60_and_80_columns_in_both_languages (new note in en + vi) + snapshot_notices (s10 goldens).
- notice told twice or not at all: test crates/vr-ide/src/ssh_conn/actions_tests.rs::an_sshfp_mismatch_is_told_once_as_a_warning (two State events → one Warning notice).
- notice hints ssh-keygen: test ssh_dialogs_tests.rs::the_notices_read_as_the_spec_says (exact en text, no `ssh-keygen`).
- i18n in one language only: `--lib i18n` key parity + the en/vi fit test.
- client-screen cases (background, disposed, sign-out, double submit, queues): n-a: no new state, thread or queue; the notice rides the existing seen-once `state_changed` path.

- r2 step 5 (09:42Z): green, goldens read by eye, guard clean (details below). Code and tests are FINAL; only notes and the hand-off remain.

### New states (round 2)
None: no state, thread, job, branch or cache added. classify_exit picks between two existing blocking classes; the notice uses the existing `Note` + `state_changed` seen-once path; the row reuses `detail_class`.

### Fix round 2 evidence (qa-artifacts/FR-OSSH10b/, all via run-heavy.sh, CARGO_TARGET_DIR there, CARGO_PROFILE_DEV_DEBUG=0)
Red: see r2 step 3 (r2_red_remote.log, r2_red_ide.log, r2_red_e2e.log). Green (`green_r2.out`, `green_r2b.out`):
```
cargo test -p vr-remote --lib                                        ok. 108 passed; 0 failed           (g2_remote_lib.log)
cargo test -p vr-remote --test master                                ok. 39 passed; 0 failed            (g2_remote_master.log)
INSTA_UPDATE=always cargo test -p vr-ide --lib -- s1_i_error_states  ok. 1 passed                       (g2_snaps.log)
INSTA_UPDATE=always cargo test -p vr-ide --lib -- snapshot_notices   ok. 1 passed                       (g2_snaps_s10.log)
cargo test -p vr-ide --lib -- ssh_conn:: ssh_dialogs ssh_form i18n explorer
                                                                     ok. 639 passed; 0 failed; 2 ignored (g2_ide2.log)
cargo test -p vr-ide --test ssh_e2e -- real_sshd_unknown_host_key real_sshd_sshfp
  real_sshd_sshfp_mismatch_is_refused_without_a_dialog ... ok
  real_sshd_unknown_host_key_asks_and_changed_key_blocks ... ok
  real_sshd_unknown_host_key_asks_with_verify_host_key_dns ... ok   ok. 3 passed; 0 failed           (g2_e2e.log)
guard: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings → exit 0, Finished `dev` profile (g2_guard.log)
```
The first related run (g2_ide.log) had 1 failure, `ssh_dialogs_tests::snapshot_notices`: the new note in `every_note()` adds a block to the s10 goldens, which the brief's golden list did not name. Its `.snap.new` (en) showed exactly the new block; removed with rm, both s10 goldens regenerated once (g2_snaps_s10.log), then the related set again: 639 passed (g2_ide2.log). The guard ran before that regen; only .snap files changed after it.
Goldens read: s1i `_160x48` en `  SSHFP mismatch · Details`, vi `  SSHFP không khớp · Chi tiết` (beside `host key check failed · Details` in the same chunk); s1i `_80x24` unchanged (`SSHFP mismatch` / `SSHFP không khớp`, the 17-cell room). s10 en: `web-prod: the host key of host.example does not match its SSHFP record; not` / `connected (Details in its explorer menu)  (Esc)`; vi: `web-prod: khóa của host.example không khớp bản ghi SSHFP; chưa kết nối (xem Chi` / `tiết trong menu của nó ở thanh khám phá)  (Esc)`. Each adds one 2-row block and nothing else. No `.snap.new` left; no probe sshd (port 50423 free), no e2e temp dir left (`/tmp/e2s-*` none).
The combined-case e2e was feasible with the round-1 shim (`SSHFP_SHIM` / `ssh_with_sshfp` already in ssh_e2e.rs) plus a known_hosts line for `[localhost]:<port>` with another key, so it is added (third part), not deferred.

### Self-review (round 2)
- classify_exit only reorders between two blocking classes, so no state that refused before is accepted now; the question-time check `host_key_dns_mismatch` is unchanged and the combined stderr still matches it (test). The order rule follows ssh's code (verify_host_key's SSHFP block before check_host_key's HOST_CHANGED block, same in 8.4 / 9.6 / 10.2) and the live 10.2p1 capture.
- SEC-S2-16: lines are still read only from ssh's own part of the tail (before SERVER_TEXT, not from a cut tail); the comparison is whole-line equality or ssh's exact prefix, as before.
- Notice text has no `ssh-keygen` and no raw key; name and host are cut and sanitized by `note_text` like hkc_notice.
- Comments: one trap comment in classify_exit (ssh's block order); doc comments describe behaviour; no history.

### Per-finding replies (round 2)
1. [major] master.rs:544 combined SSHFP + changed key → fixed: last warning line decides; combined stderr → HostKeyChanged (F6 notice + `ssh-keygen -R` hint), SSHFP-only → HostKeyDnsMismatch; unit test from the live 10.2p1 capture + real-sshd e2e third part, both red on 48b117f; model.rs comment fixed.
2. [minor] actions.rs:629 no notice → fixed per D-SSH2-82: `Note::HostKeyDnsMismatch`, `hkd_notice` en + vi (Warning, no `ssh-keygen` hint), told once (actions test red → green).
3. [minor] en_explorer.toml:44 row too wide → fixed: `SSHFP mismatch · Details` / `SSHFP không khớp · Chi tiết` at 160x48 (explorer test red → green, 2 goldens regenerated once and read).

### Next step
None: r2 clauses added to `## Rule compliance`; `rule-checks.sh notes-table` → ok (09:4xZ). Hand-off: DONE FR-OSSH10b.
