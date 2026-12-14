# Review S2-9 — Askpass core (commit 150c5884, base 1790abd9)
Reviewer: opus, code + security. Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/src/ssh_conn/askpass.rs:440-462 — `check_exe` refuses every group-writable folder, so the README install paths fail on user-private-group hosts (D-SSH2-8 too broad; the leader rules)
Scenario: Ubuntu default (`USERGROUPS_ENAB yes`, umask 002). On this host `~/.cargo/bin` and `~/.local/bin` are `775 rainy:rainy`, and so are `~/DEV`, `~/DEV/vr-ide` and `.worktrees`. README:187 `cargo install --path crates/vr-ide` and README:210 `./target/release/vr-ide` → `askpass_exe()` returns Err → every saved password or passphrase connection is refused (AC-3 fails for these users). The message "writable by another account" is wrong here: only the user's own group can write. It also names no folder, so the user cannot fix it. The .deb (/usr/bin) is not affected.
Ruling on the developer's question: the check matches D-SSH2-8 as written and is secure, but it is too broad. It blocks dev use (`cargo run`) on this host. It also blocks S2-25 on this host unless the e2e first copies `CARGO_BIN_EXE_vr-ide` into a 0700 tempdir under /tmp (root, sticky 1777, accepted). A CI runner with umask 022 is not blocked.
Fix (needs a D-SSH2-8 amendment): accept group write when the folder's gid is the user's private group: gid == getgid(), the /etc/group entry has the user's name and no members, and no other /etc/passwd entry uses that gid as its primary group. Anything else, or a group not found in /etc/group, stays refused. In every case the error should name the folder and the fix (`chmod g-w <folder>`). Add a test for a 0775 folder whose group is the user's private group and for one with a shared group.

[major, uncertain: only when /proc is mounted with hidepid=1/2; this host is default] crates/vr-ide/src/ssh_conn/askpass.rs:398-401 — the ppid check cannot read a non-dumpable peer under hidepid
Scenario: the child calls `harden()` (dumpable 0) before it connects. Under hidepid, `/proc/<peer>/stat` is hidden from the same uid when the task is non-dumpable (`ptrace_may_access` fails on `get_dumpable != SUID_DUMP_USER`). `parent_pid` returns None → every prompt from the real master is closed → password connections always fail on such hosts. This fails closed, so it is not a security hole.
Fix: when `/proc/<peer>/stat` cannot be read, check whether the peer pid is listed in `/proc/<master_pid>/task/*/children`. The master is dumpable and has the same uid, so its entry stays visible. Test the fallback by unit-testing the children-list parser.

[minor] askpass.rs:337-343 and 398 — the ppid is read only when the request is complete, up to 5 s after accept
Scenario: the pid comes from `SO_PEERCRED`, captured at connect time. The peer can hand the socket to another process, exit, and wait for its pid to be reused by a direct child of the master. That needs a pid wrap inside 5 s, which is not practical with pid_max 4194304. Hardening only.
Fix: also read the ppid at accept and require the same value at admit, or use `SO_PEERPIDFD` where the kernel offers it.

[minor] askpass.rs:336-345 — rustix `UCred.pid` is a NonZero `Pid`, but the kernel writes 0 for a peer in a pid namespace we cannot see
In practice this fails closed: `/proc/0/stat` does not exist. Fix: read the credentials with `libc::getsockopt` into `libc::ucred` and refuse pid 0.

## Deviations
- (1) The WIRE_VERSION first line is correct and required by spike S2-1 (5). It is judged only after the token and ppid checks pass, so an unchecked peer learns nothing. The leader should update the plan line `<token>\n<prompt>`.
- (2) `Prompt.asked` (raw text in Zeroizing, Debug prints only the length) is accepted for S2-9. S2-9b must swap it for `class` before S2-10 uses it, so raw text never reaches the UI (SEC-S2-20).
- Note for S2-10: after a binary upgrade, `askpass_exe()` fails because `current_exe` resolves to "… (deleted)". Map that error to the same "restart vr-ide" message as `Asked::OtherBuild`.

Failure cases from the brief that hold: the main.rs branch is the first statement (no global allocator, ctor or panic=abort). Tokens are compared only through `same_token` (no `PartialEq`). The reply and the child's buffers are Zeroizing, and stdout is written on raw fd 1. Accept and read never block. A refusal produces no output (empty panic hook plus catch_unwind). The socket is chmod 0600 before `listen`, inside a checked 0700 folder.

## Files read
crates/vr-ide/src/main.rs (head), ssh_conn/askpass.rs, ssh_conn/askpass_child.rs, ssh_conn/askpass_tests.rs, tests/askpass_child.rs, crates/vr-remote/src/ssh/argv.rs:25-45, rustix 1.1.6 net/types.rs UCred and sockopt.rs; workspace 04_dev_S2-9.md, 02_plan-ssh2.md "Askpass (S2-9)", 02_threat-model-ssh2.md SEC-S2-11..20, 04_dev_S2-1.md (2), (5) and the S2-9 decisions, decisions.md D-SSH2-8..10, 02_tasks-ssh2.md S2-9 and S2-25 rows, user-rules.md USER-13 and USER-21, README.md install lines.

## Rule check S2-9
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-11 | pass | main.rs:14 is the first statement; `harden()` comes before any I/O; E `a_granted_secret…` (status owner 0, core 0 0) and `askpass_mode_creates_no_file_under_home`; `askpass_exe` gives the resolved path and checks file and folders (too strict: major 1) |
| SEC-S2-12 | pass | `master_env` sets only the 4 ASKPASS_ENV names (U test); `Replier::secret` drops `Secret` and zeroizes the reply buffer; the secret never goes into argv or env |
| SEC-S2-15 | pass | 0700 folder checked, 0600 set before listen, unlinked on drop only when dev and inode match; SO_PEERCRED uid at accept; ppid == master; `same_token` with no early exit; 5 s, 8 KiB, ≤ 8 clients, one request each; U tests for each check. The hidepid case fails closed (major 2) |
| SEC-S2-20 | pass | every child refusal exits 1 with empty stdout and stderr (4 E tests); no prompt echo; Debug hides the text |
| AC-3 (channel) | pass | grant → `secret\n`, exit 0 (E). Install paths: major 1 |
| AC-4 (channel) | pass | `confirm` → `yes\n` (E `a_confirmed_host_key_prints_yes`) |
| USER-13 | pass | every check is in code and fails closed; no model decision |
| USER-21 | pass | test data are `u@h`, `/opt/vr-ide/bin/vr-ide`, `hunter2-canary`; local.md has no Private terms section to grep against |
| COST-31 | pass | the notes' Failure cases cover the brief's cases with matching tests |

CHANGES_REQUESTED

## Re-check round 1 (409fb5dd; round diff 150c5884..409fb5dd)
All four earlier findings and the qc minor are fixed. No new blocker or major.

- Major 1 (private group), checked against D-SSH2-14 and its amendment:
  - `private_group` refuses each case that should be refused: a duplicate gid entry, a group with members, a group named differently from the user, another `/etc/passwd` account with that gid as its primary group, any `+`/`-` line, a user not found, and unreadable files (which parse as empty).
  - `check_exe` applies the rule to the binary file and to every folder above it. Write access for every account is still refused, except on a root-owned sticky folder.
  - The owner check runs before the write checks, so a `chmod` hint is only ever given for a folder owned by root or by the user.
  - Each refusal is an `ExeRefused { path, problem }`.
  - The red-proof mutation F1 is recorded.
- Major 2 (hidepid). `ProcView` falls back to the master's `task/*/children` only when the peer's stat cannot be read. That list holds direct children only. At admit time only the token's own master is asked. So a process that is not the master's child cannot get in:
  - A same-uid attacker that makes itself non-dumpable to force the fallback is not in the master's list.
  - A real child of master A that sends token B fails both paths.
  - With no children list (no CONFIG_PROC_CHILDREN), the request is closed.
- Minor 3 (accept-time parent). The parent is read at accept and again at admit, and both must equal the master. The race that remains is a pid reused between the connect and the accept, which is not practical.
- Minor 4 (`SO_PEERCRED`). It is read with `libc::getsockopt`. A failed call or a returned length other than `size_of::<ucred>()` closes the connection, and so do pid <= 0 and a uid other than ours. The `unsafe` block is sound.
- qc minor (token zeroize):
  - `Token` zeroizes on drop and `hex()` returns a `Zeroizing<String>`.
  - In the child, the token from the environment and the request are both `Zeroizing`.
  - Not fixed: the copy in `master_env`'s `OsString`. Nothing can be done about it, since `Command` needs that value and the master's environment holds the token anyway.

### New findings
[minor] askpass.rs `impl Display for ExeRefused` — the `chmod g-w {p}` / `chmod go-w {p}` hint prints the path without shell quoting or sanitizing
Scenario: someone who can rename entries in a shared group-writable parent renames a user-owned 0775 folder to `x; curl … | sh`. The hint then shows a command line that runs extra commands if the user pastes it. A name with ESC or BIDI characters would also reach the UI unfiltered. Reaching this takes a contrived layout plus a paste by the user.
Fix: shell-quote the path in the hint (`'…'` with `'\''`). S2-10 must show `ExeRefused` through i18n keys built from `ExeProblem` and pass the path through `safe_text::sanitize`, never `Display` as is.

Notes (no finding):
- The private-group rule reads only `/etc/passwd` and `/etc/group`. With nsswitch `sss`/`ldap`, a directory account whose primary gid equals the local private gid would not be seen. That depends on a gid collision the admin controls. It can be accepted as a residual risk or closed later by refusing when nsswitch lists sources other than files or systemd.
- S2-10 must keep the user-facing text in i18n (en+vi); the `Display` strings are English only.

### Files read (round 1)
Round diff of askpass.rs, askpass_child.rs and askpass_tests.rs (FakeProc, hidepid, private-group and zeroize tests); 04_dev_S2-9.md "Fix round 1"; decisions.md D-SSH2-14 and its amendment; crates/vr-ide/Cargo.toml (libc 0.2.191 is already a direct dependency).

## Rule check S2-9
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-11 | pass | the askpass branch in main.rs is unchanged; `check_exe` follows D-SSH2-14 (file and folders, private group only, o+w refused); U `a_folder_and_binary_writable_only_by_the_private_group_are_accepted` and `the_askpass_exe_refuses_…` |
| SEC-S2-12 | pass | the secret path is unchanged; the token is zeroized on drop, in `hex()` and in the child's request (U `tokens_and_their_text_are_zeroized`) |
| SEC-S2-15 | pass | uid and pid > 0 from libc `SO_PEERCRED` with a length check; parent == master both at accept and at admit; the hidepid fallback admits only a pid in the token's master's children list (U `under_hidepid_…` ×2, `a_peer_whose_parent_changes_after_accept_is_closed`, `the_children_lists_of_every_task_are_read`) |
| SEC-S2-20 | pass | child refusal output is unchanged (E tests unchanged, 8/0 in the notes); the `ExeRefused` text goes to S2-10 with the sanitize note (minor) |
| AC-3 (channel) | pass | the README install paths under umask 002 are now accepted through the private-group rule; grant → `secret\n` |
| AC-4 (channel) | pass | `confirm` → `yes\n` unchanged |
| USER-13 | pass | the private-group decision and the parent check are made in code and fail closed |
| USER-21 | pass | new test data use `u`, `w`, `/home/u` and pid 4242; nothing private |
| COST-31 | pass | the notes list the 5 fixes, each with a test and a red mutation F1–F5 that was then restored |

APPROVED
