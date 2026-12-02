# Review R14 — Client ssh bootstrap (code + security)

Reviewer tools: Bash (read-only), Read, Write (this file only), Skill, SendMessage, SubagentHandback.
Scope: worktree `.claude/worktrees/r14`, commit 2c6cffe (`git show HEAD`). No suites run.

## Files read
- crates/vr-remote/src/ssh/argv.rs — read
- crates/vr-remote/src/ssh/control.rs — read
- crates/vr-remote/src/ssh/install.rs — read
- crates/vr-remote/src/ssh/mod.rs — read
- crates/vr-remote/src/ssh/process.rs — read
- crates/vr-remote/src/ssh/scripts.rs — read (every script, char by char)
- crates/vr-remote/src/error.rs (diff) — read
- crates/vr-remote/tests/bin/fake-ssh — read
- crates/vr-remote/tests/install.rs — partly read: the harness list plus the tests for reinstall, tamper, truncate, parallel, root and the grep test. I spot-checked the rest against the notes.
- Contracts I followed: session.rs `Session::start` / `Shared::end`, vr-ide `ssh::Target::parse`, `ssh::argv`.

## Findings

[major] crates/vr-remote/src/ssh/scripts.rs:74 — AC-R4: a full disk during folder creation is reported as "read-only or no permission"
Scenario: The host disk is full (ENOSPC). This covers a fresh install, and also an upgrade, because a new version id means a new `$V`. `mkdir "$D"` or `mkdir "$V"` fails, `[ -e ]` is false, and the script exits 46. The user sees `NotWritable` ("cannot be written (read-only or no permission)"), but AC-R4 asks for a message that names the cause. Only the `cat` branch tells 45 from 46. Deviation 2 says the scripts do this with `[ -w ]`, but they do not do it at the mkdir steps. The unit test only maps codes, so nothing catches this.
Fix: Use the same test as the `cat` branch after each failed mkdir: `mkdir "$V" 2>/dev/null; [ -e "$V" ] || [ -h "$V" ] || { [ -w "$D" ] || exit 46; exit 45; }`. For `$D`, test its parent `${D%/*}` (a missing parent fails `-w`, see the next finding). Add a unit case to the notes for R30's sshd and mount test.

[minor] crates/vr-remote/src/ssh/scripts.rs:54,74 — a missing parent of a nested setting is reported as an unsafe folder or as not writable
Scenario: Setting `~/a/b` where `~/a` does not exist. PROBE's `w` runs `o "$H/a"`, `ls` fails, so `$3` is empty and the result is `badperm`. The user sees `BadDir`: "is a link, belongs to another user or can be written by group or others". None of that is true. Deviation 10 accepts the refusal itself, but the message is wrong.
Fix: In `w`, test `[ -e "$x" ] || return 3` and map that to its own code or `why` (for example "a parent folder does not exist"). It can share the fixed-text `why` field that `BadDir` already has.

[minor] crates/vr-remote/src/ssh/install.rs:359 — `HelloRefused` maps to a `BadDir` text that says "nothing was run"
Scenario: Session maps `Rpc(..)`, `Busy`, `Overflow`, `Invalid` and `Cancelled` answers to Hello all to `HelloRefused` (session.rs:695-702). R14 then shows "…can be written by group or others; nothing was run", but the helper did run. A helper that breaks the protocol also gets this folder message (deviation 9).
Fix: Give `BadDir` a separate `why` and have the message not claim "nothing was run" on this path. Or map only the R5 "install id unavailable" error code to `BadDir` and send everything else to `Protocol(HelloRefused)`.

[minor, uncertain] crates/vr-remote/src/ssh/install.rs:335-342 — the launch exit code is read after the process group was killed
Scenario: `Session::start` kills on `Ended` (`sh.end`, session.rs:365), and `handle.kill()` follows. Only then does `wait_timeout` read the code. If the ssh client could close stdout before it exits, SIGKILL would turn 40/41/3/4/42/126 into `None`, and the result would be generic `Ssh{code:None}`: no reinstall, no `RootRefused` prompt. OpenSSH (direct and mux client) keeps fd 1 open until it exits, so I see no real path today. fake-ssh `exec`s the shell and cannot show the problem either way.
Fix (cheap hardening): Before the kill, call `handle.wait_timeout(EXIT_WAIT)` and kill only if the process is still running. Or have the launch killer give a child whose stdout already ended about 1 s before SIGKILL.

## Judgement of the deviations
1 (error.rs, D73) accepted. 2 (exit 46) accepted; the mkdir branches need fixing (major above). 3 (probe before lookup): accepted. The probe carries no byte of the file, and an altered local file is still refused before any upload. The leader should note that SEC-R2's "before any ssh call" now reads "before any upload". 4 and 5 accepted. 6 (no reinstall on a Proto mismatch): accepted. LAUNCH execs only bytes whose sha256 equals the compiled hash, so a reinstall cannot change the answer. Plan line 356 should be amended. 7 and 8 accepted (stricter). 9: see the minor finding above. 10 accepted, with the minor about the message. 11 accepted (noexec, ENOSPC and EROFS are left to R30).

## Security notes (no finding)
- argv: the target comes only from `Target::parse` (a leading `-`, whitespace and metacharacters are refused). vr-ide's options come first, then the target, then `--` on channels, as the plan says. No user-controlled `-o`. `cwd` is the state dir, PATH is cleaned, ssh is absolute.
- Scripts: single-quoted constants (no `'`, `!`, `\` or newline). Arguments are limited to `[A-Za-z0-9._/:=-]`. `set -f` and `umask 077`. The nonce goes on stdin only. mkdir runs without `-p`. Links and owner/mode are checked on every run. The noclobber temp file and the trap remove leftovers. `mv -f` onto a link or folder is guarded.
- Verify-then-exec: the window between the hash check and `exec` is open only to the same uid or root, because every folder must be private.
- Hasher: the first of sha256sum, shasum or openssl whose path is absolute. With none, the connect fails closed before any upload.
- ControlMaster: a new 0700 per-window folder, checked with lstat. `/tmp` is refused. `-O exit` and socket removal run only for vr-ide's own master.
- Process: each child runs in its own process group, and a WNOWAIT reap prevents a kill from reaching a recycled pid. Remote text stays only in `tail`/`details`, Debug prints lengths, and `src/ssh` has no tracing.

## Rule check R14
| Rule | Status | Evidence |
|---|---|---|
| AC-R2 | pass | `argv.rs:103` login argv; BatchMode on hidden calls; `ssh_failed` → `AuthNeeded`; test `install_login_prompt_on_a_hidden_call_fails_fast` |
| AC-R3 | pass | 0700/0700/0500 (`scripts.rs:44,74` umask, chmod 0500); PROBE→LAUNCH only when present (`install_present_helper_is_not_uploaded_again`) |
| AC-R4 | fail | Unsupported, links/modes, no hasher and truncate are handled. A full disk at mkdir is reported as not writable (major finding) |
| AC-R16 | pass | `control.rs:352` `-O exit` + socket and folder removal; process-group kill |
| AC-R19 | pass | no `crates/vr-ide` file in the diff |
| SEC-R1 | pass | `c`/`o`/`w` checks in all three scripts on every call; `InstallDir::parse` rules + tests |
| SEC-R2 | pass | noclobber temp, size + sha256, trap, `mv -f`, verify + `exec` in one shell; deviations 3 and 8 accepted |
| SEC-R3 | pass | `RemoteCommand` is the only joiner (`scripts.rs:107-135`); `arg_ok`; nonce on stdin; grep test |
| SEC-R24 | pass | `control.rs:294-319` private folders, ≤ 90 bytes, no `/tmp`; user ControlPath → no option, no `-O exit` |
| SEC-R25 | pass | `FORBIDDEN` / `forbidden_word`; `BatchMode=yes` on channel and control calls (`argv.rs:117-142`) |
| SEC-R28 | pass | no sudo/su/doas/+s (grep test); exit 3 → `RootRefused`, `root=1` → `--allow-root` |
| BASE-1 | pass | diff limited to the board files + error.rs (D73) |
| BASE-2 | pass | plan signatures kept; deviations listed |
| BASE-4 | pass | trimmed test, clippy and guard output in the notes; `qa-artifacts/R14/guard.log` ends `guard exit=0` |
| BASE-9 | pass | boundary validation; no secret on argv; Debug without remote text |
| BASE-16 | pass | reuses `helper_for`, `read_verified`, `Transport`, `Session`, `details` |
| BASE-25 | pass | guard run as written (guard.log) |
| BASE-51 | pass | `scripts.rs.orig` differs from HEAD only by later rustfmt line wrapping in the tests |

CHANGES_REQUESTED

---

# Re-review R14 — fix round 1

Scope: `git -C .claude/worktrees/r14 diff` (uncommitted on top of 2c6cffe). Notes: `## Fix round 1` in 04_dev_R14.md.

## Files read
- crates/vr-remote/src/ssh/scripts.rs — read
- crates/vr-remote/src/ssh/process.rs — read
- crates/vr-remote/src/ssh/install.rs — read
- crates/vr-remote/src/session.rs (one arm) — read
- crates/vr-remote/src/error.rs — read
- crates/vr-remote/tests/bin/fake-ssh — read
- crates/vr-remote/tests/install.rs — new test names and fixtures read. I spot-checked the test bodies against the red/green log in the notes.
- Contract I followed: vr-server `conn.rs` `on_hello`. Its only `RpcError::Io` answer is "install id unavailable" (line 941); a protocol mismatch stays `Proto`.

## Findings
1. [major, AC-R4] full disk at mkdir: **fixed**. After a failed mkdir, UPLOAD checks whether the parent is writable: `mkdir "$D"` → `P=${D%/*}; [ -w "${P:-/}" ]`, and `mkdir "$V"` → `[ -w "$D" ]`. Writable → 45, else 46. A read-only file system fails `access(W_OK)` with EROFS, so it stays 46. A missing parent is caught earlier by `w`, so it never reaches this branch. A concurrent mkdir (EEXIST) passes the `-e` test. Both new tests cover the fresh install and the upgrade.
2. [minor] missing parent: **fixed**. In `w`, `[ -e "$x" ] || return 3` runs after the `-h` test, so a dangling link is still refused as unsafe. `$?` is read straight after `w ||`, so it is still `w`'s own status. PROBE answers `noparent`, UPLOAD and LAUNCH exit 43, and all three map to `NoParent { dir }` (configured dir; Debug prints no path).
3. [minor] HelloRefused text: **fixed**. Only an `Io` answer becomes `InstallIdRefused`, and its message no longer says "nothing was run". Every other refusal stays `Protocol(HelloRefused)`. The session.rs arm is purely additive (D76).
4. [minor] exit code read after the kill: **fixed**. The EOF grace is bounded:
   - `EofReader` sets the flag only when `read` returns 0. The killer waits on `wait_life` for at most 1 s, then sends the group SIGKILL in every case, so nothing leaks.
   - A hung remote keeps its stdout open, so the flag stays false and the kill is immediate. The same holds for stall, cancel, timeout and a live shutdown. The 1 s wait applies only after the child closed stdout.
   - `end()` releases the state lock before it calls the killer. `wait_life` waits on the condvar and does not hold the life lock while it waits.
   - In install.rs, the extra `EXIT_WAIT` runs only on the `Ssh` path when there is no cancel, and the kill follows.
   - Test: the fake-ssh mode `close-stdout` closes stdout and exits 3 after 0.3 s. The mutation run (grace disabled) turns the result red.

## Script hygiene
The new branches keep every expansion quoted (`"${P:-/}"`, `"$x"`) and run under the prelude's `set -f`. There is still no `'`, `!`, backslash or newline (`ssh_scripts_obey_the_character_rules`), and mkdir still runs without `-p`. Nothing else changed in the scripts, the argv or the control code.

## Rule check R14
| Rule | Status | Evidence |
|---|---|---|
| AC-R2 | pass | unchanged |
| AC-R3 | pass | unchanged |
| AC-R4 | pass | 45 vs 46 at mkdir (`scripts.rs` UPLOAD); tests `install_full_disk_at_folder_creation_is_no_space` and `install_read_only_folder_at_creation_stays_not_writable` (ENOSPC simulated; the real mount is left to R30) |
| AC-R16 | pass | the grace is bounded at 1 s and runs only after EOF; `install_shutdown_leaves_no_ssh_process` green per the notes |
| AC-R19 | pass | no vr-ide file in the diff |
| SEC-R1 | pass | link test still runs before the existence test; folder checks unchanged |
| SEC-R2 | pass | verify-then-exec unchanged |
| SEC-R3 | pass | scripts still constants; character rules hold |
| SEC-R24 | pass | control code untouched |
| SEC-R25 | pass | argv untouched |
| SEC-R28 | pass | exit 3 → `RootRefused`, now also when stdout closes first |
| BASE-1 | pass | session.rs arm recorded as D76 |
| BASE-4 | pass | `qa-artifacts/R14/fix1/guard.log` with guard exit 0 per the notes; package run green |
| BASE-51 | pass | mutation run from `process.rs.green`, restored, `cmp` identical (notes) |

APPROVED
