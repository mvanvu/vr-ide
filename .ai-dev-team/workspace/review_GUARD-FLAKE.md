# Review GUARD-FLAKE (commit 4ac9a7f, worktree .worktrees/guard-flake)

Tools available: Read, Bash (read-only use), Write (this file only), Skill, SendMessage, SubagentHandback.

## Findings
No blocker, no major.

[minor] crates/vr-ide/tests/remote_guard.rs:461-467 — the `settled_listing` doc comment says too much
Scenario: the comment says every skip or move "needs an entry that is in that read". One case breaks that. When a `/proc/<pid>/task` listing needs more than one `getdents` because the buffer fills (more than about 1000 threads with glibc's 32 KiB buffer), thread T may end after the first chunk, before the walk reaches it. Its child P then moves to a thread that was already read. R1 does not contain T, and it also misses P. The next read lists P, so R1 != R2 and one race is still caught. Two such races in consecutive reads could still both miss P. This process never has that many threads, so the code is fine. Only the comment's claim is too broad.
Fix (optional): scope the sentence: "...the thread that ended, the child reaped, or the moved child itself, which shows up in the next read".

## Judgement on the brief's questions
(a) Sound. A skip in proc_task_readdir happens when the walk resumes by index after an emitted entry is released (`next_tid` stops on a released thread, or the cached tid is gone). In `children_seq` it happens when the cached previous child is reaped. Either way the entry that disappears was emitted in R1 and is absent from R2, so R1 != R2. A move to another thread on reparent needs its old thread T to end. glibc fetches the tid list with one `getdents`, so T is in R1.tids and missing from R2.tids. Reparenting appends at the tail and a fork appends at the tail, so neither shifts earlier entries. Tids and pids are allocated cyclically, so they are not reused within milliseconds. A returned R1 == R2 therefore covers everything alive for the whole of R1, which is stronger than "lived through both". The only gap is the >1000-thread double race in the minor finding above.
(b) Fail-closed is kept everywhere. An unreadable `exe` gives `_ => true`, so the child is still treated as possibly not exec'd. It is read again and reported as it stands at the bound. A listing that never settles returns the union: tids are filtered to the ones still present, and pids are not filtered. Ended pids then read as exited, and a reused pid becomes a false violation, never a hidden one. An unlistable folder or the unreadable `children` file of a live thread still panics. The `threads()` empty-on-error path existed before this commit.
(c) Yes. `get_task_cmdline` takes one `get_task_mm` reference and loops `access_remote_vm` page by page over that same mm for the whole count, so one `read(2)` returns one image. `exe_file` belongs to the mm too, and `exec_mmap` swaps both together, only forward. So "exe = this binary, then cmdline == own" can only come from the old mm. A cmdline over 64 KiB fills the buffer (`n == size`), so the file is reopened and read again with a doubled buffer, still in one call. A short read can only come from an `access_remote_vm` failure. It gives a truncated line that is not equal to `own`, so the child counts as exec'd and is reported by that line, which fails closed.
(d) I found no way for the guard to under-report. Equal reads cover all of R1, and the union is used at the bound. The `waiting` truth table matches the old `not_execed`. The settle shares the `until` of `children_within`, so a listing that churns for about 5 s leaves no exec wait. The child is then reported as this binary, which is a false violation (fail closed). That only happens under continuous thread churn, and I did not see it in the logs.

Test oracle: `remote_guard_children_wait_for_a_forked_child_to_exec` is NOT loosened. I compared the old and new bodies line by line. It has the same three cases, the same expected values (`{sleep} 30`, `own`, the canonical `/bin/sh`) and the same bounds (500 ms hold with `ANSWER`, 2 s hold with 100 ms, 100 ms wait with `took >= wait`). Only the closures now call the hoisted `held_sleep`, `argv_in` and `end_held`, whose code is the same.

## Out-of-scope items from the notes
- crates/vr-ide/tests/ssh_e2e.rs:470, 505, 536, 1913: this is real but test-only. `fs::read` probes 32 bytes, then more, so a read that spans an exec returns the old image's first bytes followed by the new image's rest. A sample can then be misclassified (flake). A check on the start of the new argv would read the old bytes instead (possible fail-open). Worth one task: move `cmdline()` into a shared test module and use it there.
- `askpass_image` (remote_guard.rs:665): not reachable. The re-exec'd askpass never execs again. For an exemption (allow), the safe order is the opposite of the one used: read `environ` in one call first, then check `exe`. Cheap hardening that can go into the same task, not its own task.
- One-shot `/proc/self/task` reads: vr-remote tests/session.rs:880 (`child_count`, "no local process spawned") and vr-term tests/leak.rs:14. A single race can miss a child or thread, so these checks can pass falsely (fail-open, low probability). Worth one minor task to share a settled listing. vr-syntax highlight.rs only samples CPU, so the gap does not matter there.

## Files read
- `git show 4ac9a7f` (whole diff, one file)
- crates/vr-ide/tests/remote_guard.rs:340-560, 600-620, 660-676, 5668-5722 (and the old body at 2b24769)
- crates/vr-ide/src/git.rs:1125-1175, crates/vr-ide/src/reload.rs:300-320, crates/vr-ide/tests/ssh_e2e.rs:460-475, 528-540, crates/vr-term/tests/leak.rs:8-40, crates/vr-remote/tests/session.rs:870-900, crates/vr-syntax/tests/highlight.rs:1305-1330 (out-of-scope check)
- $TEAM_WS/04_dev_GUARD-FLAKE.md; $TEAM_STATE/capabilities.md (grep); qa-artifacts/GUARD-FLAKE red-new.log, red-exec.log, mutation2.log, green3.log (grep)

## Rule check GUARD-FLAKE
| Rule | Status | Evidence |
|---|---|---|
| Test oracle | pass | Same cases, values and bounds (remote_guard.rs:5689-5721 vs 2b24769); I agree in writing that the oracle is unchanged |
| BASE-1 | pass | `show --stat`: only crates/vr-ide/tests/remote_guard.rs; no product file |
| BASE-3 | pass | red-new.log 3/3 FAILED (thread walk); red-exec.log 3/3 FAILED (torn exec look); mutation2.log red for each half of the fix, then `restored` |
| BASE-6 | pass | Comments state the kernel traps (listing by position, exec swaps forward, one read = one image); no history |
| BASE-16 | pass | No existing settled listing or one-call cmdline reader (grep of crates and capabilities.md); the closures were moved out of the test and are shared; capabilities.md:339 records the new helpers |
| BASE-56 | pass | A settle loop with a union at the bound, a reordered check and a one-call read; no extra knobs |
| USER-13 | pass | The exec, settle and bound decisions are all made by code |
| USER-21 | pass | The tests use `/bin/sleep 30`, `/bin/sh` and the binary's own command line; no private names |
| COST-31 | pass | Failure cases match the diff; the n-a cases (reap at a read boundary, never-settling listing, >64 KiB cmdline) are covered by the same code path |

APPROVED
