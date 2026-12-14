# Review FR-BANNER (commit 8ae8dc3a, base df0135b2) — code + security

Tools available: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Questions from the brief, answered
1. **Is `-E <folder>/log` ssh-only?** Yes, as far as the diff can reach. OpenSSH's `log_redirect_stderr_to` moves only the log functions (`error`/`fatal`/`logit`) to the file. fd 2 stays the shared pipe. The ProxyJump child is built without `-E` and runs `closefrom(STDERR_FILENO+1)` at start, so it cannot inherit the log fd. A banner goes through `fmprintf(stderr)`, not the log. No ssh_config keyword sets a log file, and the target words allow only `-p`/`-l`. The command-line `-o LogLevel=ERROR` comes first, so it beats a `LogLevel QUIET` in the config or an Include. One residual case: a config `ProxyCommand` may inherit the log fd. That is a local program the user chose, not a remote one, so it is not a finding. Local tampering: the folder is 0700 and checked by `check_private`. `fresh` unlinks the old file and then uses `create_new` (O_EXCL, 0600), so a symlink at the path makes it fail closed. Only the same uid can swap the file between create and ssh's open.
2. **Fail-open:** I found none. ssh writes `warn_changed_key` + the SSHFP line with `error()` (a synchronous write(2)) before `ask_permission` forks askpass, so the question-time `metadata().len()`+`read_at` sees them. If the log is missing, a directory, or cannot be made, the result is `MasterError::Spawn` (no master). If ssh cannot open it, ssh exits 1 → `Other(1)`. A previous master's file is unlinked by `fresh`. The existing SERVER_TEXT cut and the rule that a cut tail gives no class still apply to the target's disconnect text in the log. Server text at ERROR level before the host key question does not occur in practice, and it could only cause a refusal.
3. **Jump host's own changed/unknown key → `Other(255)`:** this is still a refusal. In the interactive path it becomes `Fail::Unreachable`, and the Details tail (last 512 B, own lines last) still shows the jump's `Host key … has changed … verification failed.`. This is safer than before, when the class was `HostKeyChanged` with an `ssh-keygen -R` hint naming the *saved* host. In the restart path it becomes a passing failure (bounded by MAX_TRIES), where before it stopped as a login failure. No UI, i18n or test depends on the old class for a jump (searched with grep).
4. **Files outside the Files cell:** the control.rs log path, `remove_socket_dir` and the sweep are correct (the sweep accepts only a regular file named `log`; a symlink keeps the folder). The attempt.rs/attempt_tests.rs rename and plumbing are correct. fake-ssh `-E`/`own()` is correct. See finding 1 for a cleanup gap.
5. **process.rs:** see finding 3.

## Findings
[minor] crates/vr-remote/src/ssh/master.rs:777-783 — the log is left behind when the spawn fails, so the attempt's folder is never removed
Scenario: `OwnLines::fresh` creates `log`, then `spawn_on_spawner` fails → `MasterError::Spawn`. The attempt path (`attempt.rs` → `Ended::Master`) never calls `remove_socket_dir`. `registry::close` → `remove_cm_dir` (`remove_dir`) then fails on the non-empty folder, and the folder stays until the window dies and a later sweep runs. Before this diff the folder was empty on this path.
Fix: in `spawn_master`, on the `spawn_on_spawner` error, `let _ = fs::remove_file(&log);` before returning `Spawn`.

[minor] crates/vr-remote/src/ssh/master.rs:896-904 (+ supervisor.rs:203, error.rs:39-50) — in the restart path, a jump banner of 16 KiB or more pushes ssh's own lines out of Details
Scenario: in the reconnect/restart path, `restart_reason` → `vr_remote::error::details` keeps the *head* 16 KiB. `stderr_tail()` is now up to 16 KiB of stderr (the jump banner) followed by the own lines, so a banner of 16 KiB or more drops ssh's own error lines from Details for `Other`/`Refused`/`Timeout`. Before the change, the single stream's tail kept ssh's last lines. The class itself is unaffected.
Fix: in `Master::stderr_tail`, keep only the last `STDERR_TAIL - own.len()` bytes of stderr so the total stays ≤ `STDERR_TAIL` with the own lines whole, and add a case with a 16 KiB banner.

[minor] crates/vr-remote/src/ssh/process.rs:10,104,307-311,339-360,571 — the diff leaves dead code
`StderrNow`, `Proc::stderr_now` and `Shared::now` no longer have a caller outside their own test (verified with git grep). process.rs is in the Files cell.
Fix: remove them, their test and the module-doc sentence (here or in a follow-up task).

[minor] stale wording
master.rs:11 says "the changed-key marker stays on stderr", but it is now in the `-E` log. The control.rs `sweep_stale` doc says "holding anything but sockets", but the folder may now also hold `log`. The test name `master_changed_host_key_is_read_from_stderr_without_any_prompt` and the constant `SSHFP_MISMATCH_STDERR` (now fed as own lines) also still say stderr.
Fix: reword them.

Notes:
- `qa-artifacts/FR-BANNER/mutation.log` does not contain the `restored-identical` line the notes cite. I checked independently: `cmp master.rs.green <(git show 8ae8dc3a:…/master.rs)` is identical.
- At review time the worktree holds an **uncommitted** swap in master.rs:862 (`classify_exit(code, stderr, own)`), with qc's `qa-artifacts/FR-BANNER/qc/master.rs.orig` beside it. This is qc's mutation in progress, not the commit. The leader must confirm the worktree is clean (`git status`) before merging.

## Files read
git show 8ae8dc3a (all 8 files); master.rs (classify_exit, wait_up/gone, spawn_master); control.rs (close, close_left, sweep); supervisor.rs (restart_reason, start_master); error.rs details; attempt.rs (run, details, fail mapping); registry.rs (close, remove_own_folder, on_question); process.rs (grep); 04_dev_FR-BANNER.md; red.log, red2.log, mutation.log; user-rules.md USER-21.

## Rule check FR-BANNER
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-15 (brief: host-key decisions never steered by remote text toward accepting; no fail-open) | pass | `classify_exit` takes the host key classes only from `own`; the question-time `host_key_dns_mismatch` reads only `OwnLines`; the matchers only refuse; the fail paths above all fail closed; tests `master_exit_host_key_classes_read_only_ssh_s_own_lines`, `…keep_their_class_after_any_jump_banner`, e2e `real_sshd_jump_banner_…_still_asks` |
| BASE-3 | pass | red.log: 2 failures before the fix (HostKeyDnsMismatch vs HostKeyFailed; Other vs HostKeyDnsMismatch); red2.log: e2e with no dialog before the fix; mutation.log: 5 tests added after the code go red |
| BASE-16 | pass | `OwnLines` has no existing equivalent (process.rs tails a pipe, not a file); RealSshd/World/fake-ssh were reused; capabilities line added |
| BASE-51 | pass | the committed master.rs is cmp-equal to `master.rs.green` (my own check; the log line is missing, see Notes) |
| USER-21 | pass | added lines hold only jump.example, 192.0.2.10, 127.0.0.1, localhost, id_example, user@jump(.example); no AI attribution in the commit. local.md has no `## Private terms` section, so the deny-list grep could not run |

Round 0 verdict: approved (4 minors).

## Re-check (quick pass 1)
Diff read: `git show da84e3f8` (base 8ae8dc3a) only. The worktree is clean now (only the untracked `dist`); qc's swap is gone.

Each earlier finding:
1. **Log left after a failed spawn — closed.** `with_fresh_log` (master.rs:742-754) removes `log` when `start` fails and returns `Spawn`. `spawn_master` (master.rs:796) now calls it in place of the separate fresh + spawn.
2. **Big banner hides ssh's lines in restart Details — closed for plain text, one residue.** `stderr_tail` (master.rs:910-918) trims the front of stderr to `DETAILS_MAX - own.len() - 1` bytes, so the raw text is at most `DETAILS_MAX` and the own lines come last and stay whole.
   Residue [minor, master.rs:914]: the budget counts raw bytes, but `error::details` checks `DETAILS_MAX` *after* `sanitize_line`. That function grows a control byte to `^X` (×2), an invalid byte to U+FFFD (×3), a C1 or BIDI char to `<U+XXXX>` (×4 or more). A jump banner of about 8 KiB of control bytes can still push ssh's own lines past the head cut in the restart Details. This needs a hostile jump, affects only the Details text and moves no class, so it does not block.
   Fix: budget `room / 4` for the stderr part (or measure with `details` itself), and add a test case with a banner of `\x01` bytes.
3. **Dead code — closed.** `StderrNow`, `Proc::stderr_now`, `Shared::now`, the module-doc sentence, the process.rs test module and the `process_stderr_now_…` integration test are removed. git grep on da84e3f8 finds no reference left. The unit-test module was the only user of the `Write`/`OwnedFd` imports there, so I checked that the imports are still used elsewhere in process.rs: `OwnedFd` is still imported at the top. The notes' guard claim covers unused-import warnings, and I did not rerun it (COST-2).
4. **Wording — closed.** master.rs:11, the `sweep_stale` doc, the test `master_changed_host_key_is_read_from_ssh_s_own_lines_without_any_prompt`, and `SSHFP_MISMATCH_LINES` in both test files are all reworded.

**SEC-S2-15:** `classify_exit`, `host_key_dns_mismatch`, `OwnLines::fresh/read`, `master_argv` (`-E`) and `gone` (`classify_exit(code, &self.own.read(), &self.proc.stderr_tail())`, master.rs:875) are byte-unchanged in da84e3f8. registry.rs, attempt.rs and fake-ssh are untouched. The trim changes only the text `stderr_tail()` returns for Details, which never feeds a class. No fail-open.

**New tests red on the old code:**
- `master_big_jump_banner_leaves_ssh_s_own_lines_in_details`: on 8ae8dc3a the raw text is 16 KiB of `b` followed by the own lines, so `raw.len() <= DETAILS_MAX` fails. `details` would also keep only the first byte or so of `Host key verification failed.`, so the `contains` check fails too. Red.
- `a_failed_start_leaves_no_log_file`: this targets the new helper, so on the old code it does not compile. Its red is the old behaviour moved into the helper (no `remove_file`), and with that its `!log.exists()` check fails, which matches the panic text the notes quote. It pins the helper, not the call: if `spawn_master` stopped using `with_fresh_log`, the test would stay green. That is acceptable for a one-call helper.
- Evidence gap (minor): the notes cite red runs for both tests, but there is no red log for quick pass 1 under `qa-artifacts/FR-BANNER/`. The static trace above agrees with the panic messages quoted.

Files read: `git show da84e3f8` (5 files); vr-git `sanitize_line`; vr-remote `error::sanitize`/`details`; 04_dev_FR-BANNER.md `## Quick pass 1`.

## Rule check FR-BANNER (quick pass 1)
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-15 | pass | classify_exit, host_key_dns_mismatch, OwnLines, master_argv and gone unchanged (master.rs:875); only the Details text is trimmed |
| BASE-3 | pass | big-banner test red on 8ae8dc3a by trace (size and `contains` checks); helper test red with the helper lacking `remove_file` (notes' panic text); the red log file itself is missing (evidence gap, minor) |
| BASE-16 | pass | reuses `OwnLines`, `error::DETAILS_MAX`, the fake-ssh `jump-banner` fixture and the Rig; no new duplicate; dead `StderrNow` removed |
| BASE-51 | pass | no experiment in this pass per the notes; worktree clean at re-check (`git status`: only `dist`) |
| USER-21 | pass | added lines: `b` repeats, "no ssh", existing placeholders; commit has no AI attribution |

Quick pass 1 verdict: approved (1 minor residue).

## Re-check (quick pass 2)
Diff read: `git show d5582f45` (base da84e3f8) only: master.rs (1 line + comment) and tests/master.rs (one new test). Worktree clean (only the untracked `dist`).

**The residue is closed: `/4` covers every expansion.** `stderr_tail` now gives stderr `(DETAILS_MAX - own - 1) / 4` raw bytes (master.rs:916). Worst-case growth of one raw byte through `from_utf8_lossy` + `sanitize_line` + the U+2028/9 replace in `error::sanitize`:

| Input | Raw bytes | Output | Ratio |
|---|---|---|---|
| C0 control 0x00–0x1f (not tab) | 1 | `^X` | 2 |
| 0x7f | 1 | `^?` | 2 |
| invalid byte, or a char cut by the front trim | 1 | U+FFFD | 3 |
| C1 U+0080–U+009F | 2 | `<U+XXXX>` (8) | 4 |
| U+061C | 2 | 8 | 4 |
| BIDI U+202A–E, U+2066–9, U+200E/F, U+2028/9 | 3 | 8 | 2.67 |
| tab, `\n`, `\r` at line end | 1 | 1 or 0 | ≤ 1 |

The maximum is ×4, so the sanitized stderr part is ≤ `DETAILS_MAX - own - 1`, and with the `\n` separator ssh's own lines start inside the head cut.

Note (not a finding): if ssh's own lines also contain characters that grow, the tail of the own lines can still be cut, by at most their own growth. ssh's log already vis-encodes most such bytes, so only `\a`/`\b`/a mid-line `\r` could grow, and only from a target's text, which never follows the host key refusal. This does not depend on the banner, and it was already the case before this task.

**Test:** `master_expanding_jump_banner_leaves_ssh_s_own_lines_in_details` covers ×2 (`\x01`), ×4 (U+0085) and ×2.67 (U+202E), with 8192 units each. Invalid bytes (×3) and U+061C (×4) are not in the test, but they fall under the same bound.
Red: `qa-artifacts/FR-BANNER/qp2/red.log` fails at master.rs:1944 for `"\u{1}"` ("16384 bytes", own line missing) on the da84e3f8 budget, so the test is red on the old code and the fix makes it green (the notes give the green).

**SEC-S2-15:** only `Master::stderr_tail` changed. `classify_exit`, `host_key_dns_mismatch`, `OwnLines`, `master_argv` and `gone` are untouched, so no host-key class changes and nothing fails open.

**New issues:** none. The banner part of the restart-path Details is now at most about 4 KiB, which is fine for Details; the interactive path shows only its last 512 B anyway.

Files read: `git show d5582f45`; `qa-artifacts/FR-BANNER/qp2/red.log`; the earlier reads of vr-git `sanitize_line` and vr-remote `error::sanitize`/`details`.

## Rule check FR-BANNER (quick pass 2)
| Rule | Result | Evidence |
|---|---|---|
| SEC-S2-15 | pass | diff touches only `stderr_tail` (Details text); every host-key class path unchanged |
| BASE-3 | pass | qp2/red.log: new test FAILED on the da84e3f8 budget (`"\u{1}"`, own line missing); green with `/4` |
| BASE-16 | pass | reuses `error::DETAILS_MAX`, the fake-ssh `jump-banner` fixture and the Rig; no new helper |
| BASE-51 | pass | worktree clean at re-check (`git status`: only `dist`); no leftover experiment |
| USER-21 | pass | added lines hold only Unicode test units and existing placeholders; commit author mvanvu, no AI attribution |

APPROVED FR-BANNER
