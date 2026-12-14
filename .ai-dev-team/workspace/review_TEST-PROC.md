# Review TEST-PROC (diff 0b06ce9b..5077869d)

Tools available to me: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

## Findings

[major] crates/vr-ide/tests/remote_guard.rs:5734-5745, 5782-5800 (same pattern: crates/vr-core/src/testutil.rs:838-848, crates/vr-ide/tests/ssh_e2e.rs:2610-2618). The new exec tests take their first look before the child has its own memory image.
Scenario: `Command::spawn` without `pre_exec` uses glibc `posix_spawn` (CLONE_VM|CLONE_VFORK). The parent resumes from `exec_mm_release`, which is the first step of `exec_mmap` and runs before `tsk->mm = mm`. Until that switch, `/proc/<child>/environ` and `cmdline` show the test process's own image. `mm_access` skips the ptrace check because `mm == current->mm`. Under CPU load, wake-up preemption keeps the child in that window, so the first look reads this binary's environment (no variable, no `Z_MARK`) or its command line. That makes the tests red falsely: "looks without the variable", `env.is_empty()` failing, and "cut"/"torn" reads. qc's loaded run (`qa-artifacts/TEST-PROC/qc/run.log`, 8 busy loops) already shows `remote_guard_askpass_carry_check_reads_through_an_exec` red in rounds 1 and 2, and `..._takes_an_empty_environment_as_none` red at line 5798 (`assert!(env.is_empty())`). An `env_clear` child can only read non-empty inside this window. The vr-core `read_once` test and the ssh_e2e command-line test have the same first-look pattern, so expect the same once qc's loaded procfs and e2e runs finish.
Fix: in each such test, before the first look, wait (bounded) until `/proc/<pid>/exe` is no longer `/proc/self/exe`. Or spawn through the fork path with a no-op `pre_exec`, as `held_sleep_env` does. There `spawn()` returns only after the CLOEXEC pipe closes, which happens after the mm switch. Prove it with one run under qc's load script.

[minor] crates/vr-ide/tests/remote_guard.rs:566-591, 597-605 — `carries_askpass` still fails open on a 10 ms timing guess.
Scenario: `children_within` returns a child as soon as its argv shows. `get_mm_cmdline` serves argv once `arg_end` is set, and that is inside `create_elf_tables` while `env_start == env_end` is still set during the envp copy. If the child is descheduled or faults for more than 10 ms in that loop, which is likely when `run-heavy` nices the tests and runs them on a loaded runner, every look sees "set up and empty". A child that is about to carry the variable then reads as not carrying. This is narrower than before, but the doc says "fails closed".
Fix: make the state exact and drop `EMPTY_FOR`. `load_elf_binary` assigns `mm->start_code` (stat field 26, index 23) only after `create_elf_tables` returns, and a fresh mm has it at 0. So treat the environment as "set up and empty" only when `start == end != 0` and field 26 is not 0. Check this against fs/binfmt_elf.c. Keep the current mutation, and add one for the `start_code` condition.

## Judgement on the brief's questions
- (a) See both findings. The EACCES → `true` path is never hit in today's suite (both full runs are green). Note that a non-dumpable direct child (none today) would be reported as "carried an askpass variable", which is a misleading message.
- (b) Sound. `test_only` skips `testutil.rs` by name, the module is under `cfg(any(test, feature = "test-util"))`, and `test-util` is turned on only in `[dev-dependencies]`. The API is acceptable.
- (c) I found no false red. A thread that ends gives ENOENT on open with its path gone, so it is skipped. A dying task's `children` reads empty. A gone or zombie `n` takes the `!alive(n)` branch. Re-raising in `finish` is correct.
- (d) Not a finding. `common::cmdline` is used only in failure-message text in ssh_e2e (l.1395, 1398, 2456) and for vr-remote helpers that do not exec again. It could delegate to `read_once` in one line (optional).
- (e) Note only. It predates this task, and `/proc/self/task` of a live process is always listable. Making it panic is a trivial follow-up.

## Files read
- `git diff 0b06ce9b..5077869d` (5 files, whole)
- crates/vr-ide/tests/remote_guard.rs:360-395, 462-490, 596-640, 2110-2175
- crates/vr-ide/tests/ssh_e2e.rs:380-560, 530-790, 1380-1410, 2440-2470
- crates/vr-remote/tests/common/mod.rs:472-480, 600-645; crates/vr-ide/tests/ssh_sources.rs:30-60, 320-350; crates/vr-core/src/lib.rs:8-20; Cargo.toml `test-util` grep; askpass_child.rs / vr-server main.rs dumpable/subreaper grep
- $TEAM_WS/04_dev_TEST-PROC.md, review_GUARD-FLAKE.md; qa-artifacts/TEST-PROC red*.log, green*.log, green3.sh, backup/ (cmp), qc/run.sh, qc/run.log; $TEAM_STATE/user-rules.md (USER-13, USER-21); decisions.md D-SSH2-83

## Rule check TEST-PROC
| Rule | Status | Evidence |
|---|---|---|
| Oracles not loosened | pass | Existing oracles are unchanged: the `settled` wrapper keeps the "children: cannot read/list" panics, session.rs's equality and leak.rs's `(0, 0)`. `carries_askpass`, `children(n)` and `Sampler::finish` are stricter. The residual fail-open is filed as minor. |
| BASE-3 | fail | Each helper is red on the old read (red.log 38/28, 53/36, 15/4; red2.log 109/99, 3/6, 178/186; green2.log natural red 4/5 for `EMPTY_FOR`; green3.log `set_up_empty` mutation). But two new tests go red with no defect under load (qc run.log), so green is not deterministic. See the major finding. |
| BASE-16 | pass | One copy each, in `vr_core::testutil::procfs` (grep: no other `read_once`/`settled_listing`/`listing`). The remote_guard locals were removed, not copied. |
| BASE-51 | pass | red.log, red2.log and green3.log end with "restored". The committed remote_guard.rs and ssh_e2e.rs are `cmp`-equal to backup/*.final2/.final, and testutil.rs differs only by the rustfmt wrap at 834. |
| USER-13 | pass | The settle, the bound and the read order are decided in helper code. |
| USER-21 | pass | The added lines use only `sleep`, `sh`, `A_PAD`/`Z_MARK` and `/nonexistent/askpass.sock`. No hosts, projects or accounts are named. |

CHANGES_REQUESTED TEST-PROC

## Round 1 re-check (5077869d..0aa96896)

Tools available to me: Read, Bash, Write, Skill, SendMessage, SubagentHandback.

### Earlier findings
- [major] Exec tests looked before the child's mm switch: **closed**. `procfs::left_this_image` (testutil.rs:699-714) waits until `/proc/<pid>/exe` (dev, ino) differs from `/proc/self/exe`. All four exec tests call it before their first look (remote_guard.rs:5763 and 5811, testutil.rs:880, ssh_e2e.rs:2620). A false return is a recorded failure, not a skip.
  - The signal is sound. `proc_exe_link` goes through `get_task_exe_file`, which reads `task->mm->exe_file` under `task_lock`. `begin_new_exec` runs `set_mm_exe_file(bprm->mm, bprm->file)` before `exec_mmap`, and older kernels did the same in `flush_old_exec`. `exec_mmap` sets `tsk->mm = mm` under `task_lock`, after `exec_mm_release` wakes the vfork parent. So `exe` and `environ`/`cmdline`/`stat` all read the same `task->mm` pointer. If exe differs from the parent's, the child is on its own mm, and every later read sees the new image or a fresh mm with zeroed bounds. Both cases are handled: the read is empty, and `set_up_empty` is false until `start_code` is set.
  - Proof: M1 (wait disabled) under 8 `yes` is red in 3 targets (r1/run.log:57-78). With load, the final code is green 5/5 askpass, 3/3 procfs and 3/3 ssh_e2e cmdline-exec. `remote_guard` whole: 36 passed (whole.log).
- [minor] The `carries_askpass` 10 ms EMPTY_FOR guess failed open: **closed**. EMPTY_FOR is gone, and `set_up_empty` now also needs stat field 26 `start_code` (index 23) != 0 (remote_guard.rs:607-609). This matches fs/binfmt_elf.c. `mm_alloc` zeroes the mm. `create_elf_tables` sets `env_end = env_start = p`, copies envp, then sets `env_end = p` and calls `copy_to_user(auxv)` (a compiler barrier). `load_elf_binary` assigns `mm->start_code` only after `create_elf_tables` returns. `do_task_stat` prints `start_code` before `env_start`/`env_end`, and a process that may not be inspected shows `1` / `0 0`, which correctly gives false. `start_code` cannot be 0 for a loaded image because of `mmap_min_addr`. A non-ELF format would fail closed (Err at the bound). Proof: M2 (start_code condition removed) is red 2/3 under load; M3 is red at the bound.
- [note] The EACCES branch was reported as "carried": **closed**. `Result<bool, String>`; the caller reports anything but `Ok(false)` (remote_guard.rs:2155-2165), with the same ssh-master and re-exec exemptions as before. New test on pid 1; M4 is red.

### New fail-open paths
None found. `Ok(false)` is returned only for an exited child, or when the current image is fully loaded with an empty environment. An `Err` of another kind followed by `set_up_empty` still implies an empty environment. A zombie or an exiting task (mm NULL) shows `start_code` 0, so the check keeps looping until `exited`.

### New findings
None blocking. Notes (no change required):
- remote_guard.rs:599-609. "Non-zero `start_code` ⇒ final bounds" relies on store and load order. That holds on x86 (TSO, and this host). On a weakly ordered runner (arm64), with no `smp_wmb`/`smp_rmb`, a stale `env_end == env_start` could pair with a fresh `start_code` for a few nanoseconds. That is `uncertain`, and depends on the CI architecture, which I have not seen. Cheap hardening: when `set_up_empty` is true, read `environ` once more and use it if it is not empty.
- remote_guard.rs:5830-5847. On a root runner, or where the test owns pid 1, the pid-1 test prints "skipped" and passes without proving anything. M4 proved it here.

## Files read
- `git diff 5077869d..0aa96896` (3 files, whole)
- crates/vr-ide/tests/remote_guard.rs:396-480, 2130-2175, 5740-5765
- $TEAM_WS/04_dev_TEST-PROC.md (round 1); qa-artifacts/TEST-PROC/r1/run.sh, run.log, whole.log; `cmp` of the worktree against r1/*.final (all 3 equal); $TEAM_STATE/capabilities.md (grep left_this_image)

## Rule check TEST-PROC
| Rule | Status | Evidence |
|---|---|---|
| Oracles not loosened | pass | All asserts are kept or made stricter. `reads_through` counts `Err` as missed, the empty-environment test needs exactly `Ok(false)` and also asserts `own`, and the procfs and ssh_e2e tests record a false `left_this_image`. The guard reports `Err` (fail closed). |
| BASE-3 | pass | M1 is red in all 3 targets under load. M2 is red 2/3 under load, M3 at the bound, M4 at once (r1/run.log). The final code is green under load 5+3+3 and green whole (whole.log 36/0, ssh_e2e 15/0). |
| BASE-16 | pass | `left_this_image` exists once, in `vr_core::testutil::procfs`, and is used by all 4 tests. `not_execed` is the guard's per-look check (it also needs the command line), not a copy. |
| BASE-51 | pass | Each mutation is followed by `restored` (cp + cmp) in run.log. "final files equal to r1/*.final". The worktree is `cmp`-equal to r1/*.final now. |
| USER-13 | pass | The image wait, the bound and the "set up" decision are made in helper code. |
| USER-21 | pass | The added lines name only sh, sleep, pid 1 and `/nonexistent/askpass.sock`. |

APPROVED TEST-PROC
