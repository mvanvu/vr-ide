# FR-BANNER A jump host's banner must not decide the host key class

Tools available: Bash, Read, Edit, Write, Skill, Agent, ToolSearch (deferred: Monitor, TaskStop, WebFetch, ...), claude-artifacts / Claude Docs MCP (not used).
Worktree /home/rainy/DEV/vr-ide/.worktrees/fr-banner, branch team/fr-banner, base df0135b2.

## Progress
- step 0: notes created; read board row, D-SSH2-81/82/64/79, 04_dev_FR-OSSH10b.md, review_FR-OSSH10b.md, SEC-S2-15/16; read master.rs (classify_exit, host_key_dns_mismatch, master_argv, Master), process.rs, control.rs, argv.rs, attempt.rs, registry.rs on_question, supervisor.rs restart_reason, tests/master.rs, tests/bin/fake-ssh, ssh_e2e.rs real-sshd cases, tests/common RealSshd.

## How ssh's own lines are told apart from banner text (written before editing)

Where the bytes come from today. The master is `ssh -N` with one stderr pipe. A `ProxyJump` (or a config `ProxyCommand`) child of the master inherits that same fd 2. OpenSSH builds the ProxyJump child as `ssh [-l u] [-p n] [-J …] [-F cfg] [-vvv] -W '[%h]:%p' <jump>` (ssh.c): our `-o LogLevel=ERROR` is not passed on, so the jump ssh runs at its config's level (default INFO) and prints the jump host's userauth banner with `fmprintf(stderr, …)` (sshconnect2.c `input_userauth_banner`, shown when log_level >= INFO). The banner is server text: any bytes, newlines included, no prefix. So on the shared pipe a banner line can be byte-identical to ssh's `@    WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!     @` or `Update the SSHFP RR in DNS …` line.

Candidates considered:
- Ordering: the jump's banner always comes before the master's own kex output, but the pipe carries no marker the banner cannot also print, so "which lines come after the jump finished" cannot be known from the pipe. Rejected.
- Prefixes / line format: ssh's log lines on stderr end in `\r\n` with no prefix; a banner can hold `\r\n` too. Rejected.
- `LogLevel` for the jump (banner is not shown below INFO): vr-ide cannot set options of the child ssh builds; a config `ProxyCommand` can print anything. Rejected.
- `ControlPersist` (ssh sends the proxy's stderr to /dev/null): forks the master away; SEC-S2-14 keeps `ControlPersist=no`. Rejected.
- **A separate channel: `-E <file>`** (chosen). `-E log_file` makes ssh send its own log output (every `error()`/`fatal()`/`logit()` line, which is how ssh prints the changed-key block, the SSHFP line and `Host key verification failed.`) to that file instead of fd 2 (`log_redirect_stderr_to`, OpenSSH ≥ 6.7; vr-ide needs ≥ 8.4). The ProxyJump child is not given `-E` and keeps writing to the shared stderr pipe, and a banner is never written through the log functions anyway (it goes through `fmprintf(stderr)`), so no banner byte can reach the file. ssh_config has no keyword that sets the log file, the target words allow only `-p`/`-l`, so neither the user's config nor a server can move it.

The file: `<socket folder>/log`, in vr-ide's own 0700 per-connection folder (control.rs); vr-ide removes any old one and creates it new (O_EXCL, 0600) before each master and keeps a read handle, so a master started again in the same folder never reads the previous master's lines; ssh opens it O_APPEND|O_CREAT and appends. The folder clean-up removes it with the socket.

Who reads what:
- question time (registry `on_question`, `Decision::AskHostKey`): `host_key_dns_mismatch` reads only the file (`Master::own_lines_now`). ssh writes its warning with write(2) before it starts askpass, so the read after the question sees it (a regular file has no reader-thread race).
- `classify_exit(code, own, stderr)`: the host key classes (HostKeyChanged / HostKeyDnsMismatch / HostKeyFailed) only from `own` (the file), with the existing SERVER_TEXT cut and cut-tail rule (the target's own logged disconnect text still lands in the file); AuthFailed / Refused / Timeout from either (unchanged: a wrong match there only stops automation).
- Details (`Master::stderr_tail`): the stderr tail, then the file tail, so nothing shown today disappears.

Why it cannot fail open:
- Every real warning line is ssh's own `error()` output, so it is always in the file; the file is read at question time and at exit, and the matchers are unchanged (exact lines, a match only refuses).
- Banner text cannot remove, cut or reorder lines in the file: the SERVER_TEXT cut and the "last warning line before the refusal decides" rule now look only at the file, so a banner holding `Received disconnect from …` or `Host key verification failed.` can no longer hide the real block either (today it can turn a real class into Other: fail closed but weakened).
- ssh cannot open the file → it prints "Couldn't open logfile" to stderr and exits 1 before connecting: Other(1), no dialog. vr-ide cannot create it → the master is not started (`MasterError::Spawn`).
- A host key question from the jump ssh itself stays a JumpHost prompt (askpass peer check, unchanged); the jump's own refusal lines are on the pipe and now give Other (still a refusal, shown in Details) instead of being read as the saved host's key class.

## Failure cases
(filled in before the red phase, below)
- banner carries ssh's SSHFP line → first-connection dialog: test crates/vr-ide/tests/ssh_e2e.rs::real_sshd_jump_banner_holding_ssh_s_warning_lines_still_asks (loop 1, real ProxyJump + sshd Banner); crates/vr-remote/tests/master.rs::master_jump_banner_holding_ssh_s_warning_lines_is_not_ssh_s_own; crates/vr-ide/src/ssh_conn/attempt_tests.rs (question-time read uses ssh's own lines only).
- banner carries ssh's changed-key line → dialog: same tests (loop 2 / second line).
- banner + refused unknown key → class HostKeyFailed, never HostKeyChanged / HostKeyDnsMismatch: master_jump_banner_holding_ssh_s_warning_lines_is_not_ssh_s_own; classify_exit unit cases.
- real SSHFP mismatch, real changed key, both combined still refused with their classes, also after any banner (fail-open): master_ssh_s_own_host_key_warnings_keep_their_class_after_any_jump_banner (banner empty, warning lines, SERVER_TEXT + refusal line, SSHFP line + refusal line); e2e phases 3 (changed) and 4 (SSHFP); existing real_sshd_sshfp_mismatch_is_refused_without_a_dialog (mismatch, no record, both combined) and real_sshd_unknown_host_key_asks_and_changed_key_blocks; master_sshfp_mismatch_is_read_from_ssh_s_own_lines (combined).
- banner text that introduces server text or holds ssh's refusal line hides the real block: same no-fail-open test (red before the fix: Other / wrong class).
- a master started again in the same folder reads the previous master's lines: test tests/master.rs::master_own_log_starts_empty_for_each_master.
- log file cannot be made (a folder in its place) → no master, nothing asked: test tests/master.rs::master_own_log_that_cannot_be_made_starts_no_master.
- socket folder left behind because of the log file: test tests/master.rs::master_own_log_starts_empty_for_each_master (folder gone after end).
- own log read is bounded: test src/ssh/master.rs::tests::own_lines_read_keeps_the_last_tail_bytes.
- ownership / auth fail closed / outward time limits: n-a: no new entry path or outward call; the matchers only refuse.
- concurrent writer to the log: n-a: only ssh appends (O_APPEND); vr-ide only reads; the folder is vr-ide's own 0700.

## Progress (cont.)
- step 1: design written above (`-E <socket folder>/log` = ssh's own lines; banner stays on the shared stderr pipe).
- step 2 (red phase, pre-fix code): fixture crates/vr-remote/tests/bin/fake-ssh — accepts `-E file` and writes ssh's own lines there (stderr when no -E, so it works before and after the fix); `jump-banner` file printed to stderr before the master's lines (ProxyJump child output); mode `hostkey-sshfp` (SSHFP block in own lines, then the hostkey-new question); jump-password's jump line stays on stderr. Tests added: tests/master.rs `master_jump_banner_holding_ssh_s_warning_lines_is_not_ssh_s_own`, `master_ssh_s_own_host_key_warnings_keep_their_class_after_any_jump_banner`, const `BANNER_LINES`; tests/ssh_e2e.rs `sshd_with_banner` (Banner word + SIGHUP restart, waits for the pid file) and `real_sshd_jump_banner_holding_ssh_s_warning_lines_still_asks` (ProxyJump `jumpbox` = same sshd as 127.0.0.1 with its own known_hosts and LogLevel INFO; target `localhost`). Red run started: `qa-artifacts/FR-BANNER/red.log` (cargo test -p vr-remote --test master; cargo test -p vr-ide --test ssh_e2e real_sshd_jump_banner).

## Left to do (plan, for a fresh agent)
1. control.rs: `LOG_NAME = "log"`, `pub fn log_path()` (socket.with_file_name), `remove_socket_dir` removes it, `clear_sockets` (sweep) also accepts/removes a regular file named `log`. Sweep test case in tests/master.rs `master_sweep_removes_dead_windows_folders_only` (dead folder with m + askpass + log → swept).
2. master.rs: `-E <log>` after `LogLevel=ERROR` in master_argv (+ argv test in tests/master.rs ~line 247); `pub struct OwnLines { file: Arc<File> }` with `fresh(path)` (remove old, create_new 0600, read+append) and `read()` (last STDERR_TAIL bytes via read_at, no indexing); spawn_master makes it after remove_stale_socket (`MasterError::Spawn` on failure); `Master.own`; `gone` → `classify_exit(code, &own.read(), &proc.stderr_tail())`; `stderr_tail()` = stderr tail + newline if needed + own tail; `own_lines_now()` replaces `stderr_now()`; `classify_exit(code, own, stderr)`: host key classes from own only (SERVER_TEXT cut + cut-tail on own), other classes from both; docs (module header, MasterExit, host_key_dns_mismatch). Inline test `own_lines_read_keeps_the_last_tail_bytes`.
3. tests/master.rs: classify_exit calls → 3 args (`, b""`); new `master_exit_host_key_classes_read_only_ssh_s_own_lines`, `master_own_log_starts_empty_for_each_master`, `master_own_log_that_cannot_be_made_starts_no_master`; `host_key_dns_mismatch(&m.own_lines_now().read())` asserts in the two banner tests.
4. vr-ide attempt.rs: `StderrNow` → `OwnLinesNow`, trait `stderr_now` → `own_lines_now`, `Msg::Spawned.stderr` → `own_lines`, Master impl calls `Master::own_lines_now`; registry.rs `Attempt.stderr` → `own_lines` + AskHostKey comment; attempt_tests.rs Rig gets `own: Mutex<Vec<u8>>` read by the fake's `own_lines_now`; existing SSHFP test sets `own`; new test: banner lines only in `tail` (stderr) → dialog.
5. Files outside the brief's list (report): control.rs (log path + folder clean-up), attempt.rs / attempt_tests.rs (rename + plumbing), tests/bin/fake-ssh (fixture). process.rs `StderrNow`/`Proc::stderr_now` become unused by the master (left; brief limits process.rs) — leader decides on removal.
6. Green run: cargo check; cargo test -p vr-remote; cargo test -p vr-ide ssh_conn::; cargo test -p vr-ide --test ssh_e2e real_sshd (host-key cases + new); guard. Red-proof mutations for post-fix-only unit tests (copy to qa-artifacts first, cp back, cmp). Rule compliance table, commit.

## Red evidence (pre-fix code, base df0135b2 + tests/fixture only)
`qa-artifacts/FR-BANNER/red.log`, `red2.log` (via run-heavy.sh, CARGO_TARGET_DIR there):
```
---- master_jump_banner_holding_ssh_s_warning_lines_is_not_ssh_s_own ----
assertion `left == right` failed: Update the SSHFP RR in DNS with the new host key to get rid of this message.
  left: Err(HostKeyDnsMismatch)
 right: Err(HostKeyFailed)
---- master_ssh_s_own_host_key_warnings_keep_their_class_after_any_jump_banner ----
assertion `left == right` failed: hostkey-sshfp after "Received disconnect from 192.0.2.10 port 22:2: x\r\nHost key verification failed.\r\n"
  left: Err(Other(Some(255)))
 right: Err(HostKeyDnsMismatch)
test result: FAILED. 39 passed; 2 failed   (cargo test -p vr-remote --test master; every other fake-ssh case green with the new fixture)

real_sshd_jump_banner_holding_ssh_s_warning_lines_still_asks (OpenSSH 10.2p1, real ProxyJump, sshd Banner):
no dialog with "Update the SSHFP RR in DNS with the new host key to get rid of this message." in the jump banner:
Some(Failed { fail: HostKeyDnsMismatch, details: Some("Welcome to jump.example Update the SSHFP RR in DNS ... Host key verification failed.") })
```
(the first e2e run failed earlier on a fixture gap — sshd `AllowTcpForwarding no` refused `-W`; `sshd_as_jump_host` now sets `local`; the rerun shows the defect itself: the banner turned the dialog into the SSHFP refusal.)

## Files changed
- crates/vr-remote/src/ssh/control.rs — `LOG_NAME`, `ControlMaster::log_path`, `remove_socket_dir` removes the log, `clear_sockets` (sweep of dead windows' folders) also removes a regular file `log`.
- crates/vr-remote/src/ssh/master.rs — module doc; `master_argv` adds `-E <log>` after `LogLevel=ERROR`; `OwnLines` (`fresh`, `read`); `host_key_dns_mismatch(own)` doc; `classify_exit(code, own, stderr)` (host key classes from own only, other classes from both); `spawn_master` makes the log; `Master.own`, `gone`, `stderr_tail` (stderr + own), `own_lines_now` (replaces `stderr_now`); inline test `own_lines_read_keeps_the_last_tail_bytes`.
- crates/vr-remote/tests/bin/fake-ssh — `-E`, `own()`, `jump-banner`, mode `hostkey-sshfp`, jump line of jump-password on stderr.
- crates/vr-remote/tests/master.rs — argv with `-E`; classify_exit calls with a third argument; tests listed under Failure cases; sweep case with a `log` file.
- crates/vr-ide/src/ssh_conn/attempt.rs — `OwnLinesNow` (was `StderrNow`), `MasterHandle::own_lines_now` (was `stderr_now`), `Msg::Spawned.own_lines`, docs.
- crates/vr-ide/src/ssh_conn/registry.rs — `Attempt.own_lines`, AskHostKey comment.
- crates/vr-ide/src/ssh_conn/attempt_tests.rs — fake Rig `own`; SSHFP tests set `own`; new `host_key_question_after_a_jump_banner_with_ssh_s_warning_lines_opens_the_dialog`.
- crates/vr-ide/tests/ssh_e2e.rs — `sshd_as_jump_host`, `real_sshd_jump_banner_holding_ssh_s_warning_lines_still_asks`.
- Outside the brief's list (reason): control.rs (the log file lives in and is cleaned with the socket folder; without it the folder could not be removed or swept), attempt.rs + attempt_tests.rs (the vr-ide reader must read ssh's own lines; names changed from stderr), fake-ssh (fixture must honour `-E`). Not touched: i18n/ssh/*_dialogs.toml, snapshots, process.rs.

- step 3: fix written; rustfmt --edition 2024 on the changed .rs files only; green run started (`green.log`).

## Green evidence (`qa-artifacts/FR-BANNER/green.log`, via run-heavy.sh, CARGO_TARGET_DIR there)
```
cargo check -p vr-remote -p vr-ide                     Finished, no warning
cargo test -p vr-remote                                every binary ok (lib 109, master 44, e2e_drop 9, e2e_install 9, e2e_sshd 1, install 30, reconnect 26, session 50, pty 22, fs_conformance 57, fetch 21, git 20, search 18, testkit 6)
cargo test -p vr-ide --lib ssh_conn::                  ok. 322 passed; 0 failed; 2 ignored (existing #[ignore])
cargo test -p vr-ide --test ssh_e2e real_sshd          ok. 4 passed:
  real_sshd_jump_banner_holding_ssh_s_warning_lines_still_asks ... ok   (all 4 phases, gcc present)
  real_sshd_sshfp_mismatch_is_refused_without_a_dialog ... ok
  real_sshd_unknown_host_key_asks_and_changed_key_blocks ... ok
  real_sshd_unknown_host_key_asks_with_verify_host_key_dns ... ok
guard: cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings → Finished, no error/warning/diff lines
```
## Red by mutation (tests added after the code; `qa-artifacts/FR-BANNER/mutation.log`)
master.rs copied to `qa-artifacts/FR-BANNER/master.rs.green`; mutation: classify_exit reads host key classes from stderr+own merged (old behaviour), and OwnLines::fresh neither removes the old file nor creates it new. Result: own_lines_read_keeps_the_last_tail_bytes FAILED; master_exit_host_key_classes_read_only_ssh_s_own_lines FAILED (left HostKeyDnsMismatch, right HostKeyFailed); master_jump_banner_holding_ssh_s_warning_lines_is_not_ssh_s_own FAILED; master_own_log_starts_empty_for_each_master FAILED (left Err(HostKeyChanged), right Err(HostKeyFailed)); master_ssh_s_own_host_key_warnings_keep_their_class_after_any_jump_banner FAILED. Restored with `cp`, `cmp` → identical (`restored-identical`). The tree is the one the green run compiled (no edit since).
vr-ide `host_key_question_after_a_jump_banner_with_ssh_s_warning_lines_opens_the_dialog` pins the plumbing (registry reads only `own_lines_now`); its red on the real path is the pre-fix e2e run above (no meaningful registry mutation: the registry has no stderr reader any more).

## Self-review
- Only ssh's own lines (`-E` file) decide the host key classes and the question-time refusal; matchers unchanged (exact lines, a match only refuses); banner text can neither create nor hide a class (tests above). Non-host-key classes still read both sources (jump's refused login → AuthFailed, test).
- Details show stderr then own lines; nothing shown before disappears.
- Log file: vr-ide-created 0600 in the 0700 socket folder, new per master, removed with the folder and by the dead-window sweep.
- Comments describe behaviour, no history. rustfmt only on changed files.
- Out of scope noticed: crates/vr-remote/src/ssh/process.rs `StderrNow` / `Proc::stderr_now` / `Shared::now` are no longer used by the master (only by their own tests); left because the brief limits process.rs — leader decides whether a follow-up removes them.

## HANDOVER state (context limit reached, COST-16)
Done: design, red, fix, green run, mutation red proof, notes above. Tree compiled and green; nothing left running.
Left for the next agent:
1. Add `## Rule compliance` (one row or n-a line per BASE-*, COST-* ID from dev-team/references/rule-packs.md §3 and resource-budget.md §7, plus SEC-S2-15, BASE-3, BASE-16, BASE-51, USER-21 with its quoted text from $TEAM_STATE/user-rules.md). Evidence pointers: SEC-S2-15 → host-key decisions read only ssh's own `-E` lines (tests above, e2e); BASE-3 → red.log/red2.log + mutation.log; BASE-16 → reused RealSshd/World/ssh_with_sshfp/fake-ssh Rig, classify_exit line model, existing matchers (capabilities.md: add a line for `OwnLines` / `ControlMaster::log_path` in the vr-remote ssh row); BASE-51 → master.rs.green cp + cmp identical; USER-21 → placeholders only (jump.example, host.example, 192.0.2.10, localhost, 127.0.0.1, id_example); BASE-38 → rustfmt on changed files only. Then `$TEAM_BIN/rule-checks.sh notes-table $TEAM_WS/04_dev_FR-BANNER.md <IDs>` until `ok`.
2. Commit on team/fr-banner in /home/rainy/DEV/vr-ide/.worktrees/fr-banner, staging by name: crates/vr-remote/src/ssh/control.rs crates/vr-remote/src/ssh/master.rs crates/vr-remote/tests/bin/fake-ssh crates/vr-remote/tests/master.rs crates/vr-ide/src/ssh_conn/attempt.rs crates/vr-ide/src/ssh_conn/attempt_tests.rs crates/vr-ide/src/ssh_conn/registry.rs crates/vr-ide/tests/ssh_e2e.rs (leave `dist`). Message e.g. "Read host key warnings only from ssh's own log lines, never a jump host's banner (FR-BANNER)", no AI attribution. Record the commit id here.
3. Report DONE FR-BANNER <commit>, listing the files outside the brief's list (control.rs, attempt.rs, attempt_tests.rs, fake-ssh) with their reasons.

## Files outside the Files cell, not reported first
crates/vr-remote/src/ssh/control.rs, crates/vr-ide/src/ssh_conn/attempt.rs, crates/vr-ide/src/ssh_conn/attempt_tests.rs, crates/vr-remote/tests/bin/fake-ssh were changed beyond the board row's Files cell and were not reported to the leader first; the leader accepted them and no other task holds them (reasons under Files changed).

## Reuse
| Need | Looked | Result |
|---|---|---|
| real-sshd + ProxyJump harness | capabilities.md SSH2 (S2-25) | reused crates/vr-remote/tests/common/mod.rs RealSshd, World in ssh_e2e.rs (extended with `sshd_as_jump_host`) |
| master fake | tests/bin/fake-ssh | extended (`-E`, `jump-banner`, `hostkey-sshfp`) |
| host key line matchers | master.rs classify_exit | extended crates/vr-remote/src/ssh/master.rs (matchers unchanged) |
| own-lines log in the socket folder | control.rs | new — no existing channel separates ssh's lines from the jump's stderr; `OwnLines` / `ControlMaster::log_path` added to capabilities.md |

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | Files changed lists only the host-key read path and its fixtures; out-of-cell files named above |
| BASE-2 | pass | no wire contract changed; `classify_exit` gets a third argument, all callers updated (cargo check green, green.log) |
| BASE-3 | pass | red.log / red2.log (pre-fix: HostKeyDnsMismatch instead of HostKeyFailed, no dialog in e2e); post-fix-only tests red by mutation in mutation.log |
| BASE-4 | pass | Green evidence section: cargo check, vr-remote, ssh_conn::, ssh_e2e real_sshd, guard (qa-artifacts/FR-BANNER/green.log) |
| BASE-5 | pass | cargo runs via run-heavy.sh, log in qa-artifacts/FR-BANNER/green.log; nothing left running |
| BASE-6 | pass | comments describe present behaviour (Self-review); no history comment |
| BASE-7 | n-a | developer made no commit; the leader commits |
| BASE-9 | pass | host-key class only from ssh's own `-E` file (SEC-S2-15); log 0600 in 0700 folder; matchers only refuse |
| BASE-14 | pass | runs foreground via run-heavy.sh, no wait loops |
| BASE-15 | pass | no process was stopped by name |
| BASE-16 | pass | Reuse table above; capabilities.md line added for `OwnLines` / `log_path` |
| BASE-19 | pass | Progress lines step 0..3 in these notes |
| BASE-24 | pass | no git add/commit/stash by the developer; changes unstaged |
| BASE-25 | pass | guard `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` clean (Green evidence) |
| BASE-32 | pass | D-SSH2-81/82/64/79 read at step 0 and kept (matchers unchanged, a match only refuses) |
| BASE-38 | pass | rustfmt --edition 2024 on the changed .rs files only (step 3) |
| BASE-51 | pass | master.rs copied to qa-artifacts/FR-BANNER/master.rs.green before the mutation, restored with cp, `cmp` identical (mutation.log: restored-identical) |
| BASE-54 | pass | build output and scratch only in $TEAM_WS/qa-artifacts/FR-BANNER/ (target, logs) |
| BASE-56 | pass | one new struct (`OwnLines`) and one log path; no option or setting added |
| COST-1 | pass | cargo builds/tests via run-heavy.sh (green.log) |
| COST-5 | pass | nothing left running at HANDOVER and at DONE |
| COST-16 | pass | full output in green.log / red.log, summaries quoted |
| COST-26 | pass | only vr-remote, ssh_conn:: and the real_sshd e2e cases ran |
| COST-31 | pass | Failure cases and Self-review sections above |
| SEC-15 | pass | (SEC-S2-15, threat-model-ssh2) host-key decisions read only ssh's own `-E` file, never banner text: master_jump_banner_holding_ssh_s_warning_lines_is_not_ssh_s_own, master_exit_host_key_classes_read_only_ssh_s_own_lines, e2e real_sshd_jump_banner_holding_ssh_s_warning_lines_still_asks (green.log) |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company. Examples use neutral placeholders: `example.com`, `host.example`, `id_example`, `user@example.com`, `project-a`." | pass | only placeholders used (jump.example, host.example, 192.0.2.10, localhost, 127.0.0.1) |

n-a: BASE-8 (no dependency change) · BASE-10, BASE-11, BASE-12, BASE-13 (no shared-tree, other-repo or untracked-file action; worktree only) · BASE-17 (no toolchain change) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-21 (no secrets handled) · BASE-22 (no new secret/env/config names) · BASE-23 (single entry path: the master spawn; both question-time and exit reads covered above) · BASE-26 (no rewrite) · BASE-27 (no shared data) · BASE-28 (no third-party code) · BASE-29 (no signed-in browser) · BASE-30 (no records created) · BASE-31 (no container) · BASE-33 (no other system) · BASE-34 (no step blocked) · BASE-35, BASE-36, BASE-37 (leader-owned / no UI) · BASE-39 (no schema) · BASE-40, BASE-41 (no outward write, no credentials) · BASE-42 (no test settings change) · BASE-43 (no access rule) · BASE-44 (no client fake flow) · BASE-45, BASE-46 (no UI criterion; runtime evidence is the green run on the final tree) · BASE-47 (no computed value fix) · BASE-48 (no machine state claim) · BASE-49 (no program probed with --help) · BASE-50 (developer, not a verifier) · BASE-52, BASE-53 (leader-owned / no stored value) · BASE-55 (no screens) · COST-2, COST-3, COST-4, COST-9 (merged or no polling) · COST-6, COST-7, COST-11, COST-13, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25 (no browser, golden, CI or load work) · COST-8, COST-10 (batched reads; related set per COST-26) · COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-28 (no flake) · COST-30 (reviewer) · COST-37, COST-38 (leader / profile) · COST-39 (no leaked process).

## Quick pass 1
Worktree .worktrees/fr-banner (HEAD 8ae8dc3a). Red logs: the two failing runs were taken with the tests in place and the old code (master.rs panics "the log goes with the failed start"; tests/master.rs panics "ssh's own line is in Details: 16384 bytes").
1. Log left after a failed spawn: `spawn_master` now goes through `with_fresh_log(log, start)` in crates/vr-remote/src/ssh/master.rs; on a `start` error it removes the log, then returns `MasterError::Spawn`. Test `ssh::master::tests::a_failed_start_leaves_no_log_file`. Red before (log still there), green after.
2. Big banner: `Master::stderr_tail` trims the front of the stderr part so stderr + newline + own lines is at most `error::DETAILS_MAX`; ssh's own lines are never cut by this (they are already bounded by STDERR_TAIL = DETAILS_MAX). Only the text for Details changes; `classify_exit` and `gone` are untouched, so no host-key class moves. Test `master_big_jump_banner_leaves_ssh_s_own_lines_in_details` (tests/master.rs, 20 KiB banner, hostkey-new): `details(stderr_tail())` holds "Host key verification failed." and the raw tail is within DETAILS_MAX. Red before, green after.
3. Dead code removed from crates/vr-remote/src/ssh/process.rs: `StderrNow`, `Proc::stderr_now`, `Shared::now`, the module-doc sentence and the unit test module; also the integration test `process_stderr_now_holds_everything_written_before_a_later_signal` in tests/master.rs. The earlier "out of scope" note about them is resolved.
4. Wording: master.rs module doc line 11 (changed-key marker goes to ssh's own log); sweep_stale doc in control.rs now names the log file; test renamed `master_changed_host_key_is_read_from_ssh_s_own_lines_without_any_prompt`; constant `SSHFP_MISMATCH_STDERR` -> `SSHFP_MISMATCH_LINES` in tests/master.rs and crates/vr-ide/src/ssh_conn/attempt_tests.rs.
Rule compliance rows touched: BASE-3 pass (findings 1 and 2 red then green as above); BASE-16 pass (reused `OwnLines`, the fake-ssh `jump-banner` fixture and the Rig; no new capability); BASE-51 pass (no mutation or debug edit made in this pass, so no copy to restore); SEC-15 pass (no change to classify_exit or any host-key class; only the Details text is trimmed); USER-21 pass (placeholders only).
Files to stage: crates/vr-remote/src/ssh/master.rs, crates/vr-remote/src/ssh/process.rs, crates/vr-remote/src/ssh/control.rs, crates/vr-remote/tests/master.rs, crates/vr-ide/src/ssh_conn/attempt_tests.rs.

## Quick pass 2
- Finding: `Master::stderr_tail` budgeted raw bytes while `error::details` measures after `sanitize_line` (up to 4x growth), so an expanding banner pushed ssh's own lines out of Details.
- Fix (crates/vr-remote/src/ssh/master.rs): stderr room is now `DETAILS_MAX.saturating_sub(own.len() + 1) / 4`. Only the Details trim changed; `classify_exit` untouched (SEC-S2-15).
- Test: `master_expanding_jump_banner_leaves_ssh_s_own_lines_in_details` (crates/vr-remote/tests/master.rs), banners of 8192 x `\x01`, U+0085, U+202E. Red before (failed on `\x01`, 16384 bytes shown, own line missing; log qa-artifacts/FR-BANNER/qp2/red.log), green after.
- Results: master test 45 passed; vr-remote --lib 109 passed; fmt + clippy -D warnings clean.
- Files to stage: crates/vr-remote/src/ssh/master.rs, crates/vr-remote/tests/master.rs, .ai-dev-team/workspace/04_dev_FR-BANNER.md
