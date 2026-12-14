# TEST-PROC exec-safe and settled /proc reads in test guards

Worktree `.worktrees/test-proc` (branch team/test-proc, base 4f92fc0f). Side: be. Test code only.
Order: parts 2, 3, 4 now; part 1 (crates/vr-ide/tests/ssh_e2e.rs) waits for "FR-BANNER merged — worktree updated".

## Progress
- start: read 04_dev_GUARD-FLAKE.md, review_GUARD-FLAKE.md, remote_guard.rs helpers (Listing/listing/settled_listing/cmdline/not_execed/askpass_image/carries_askpass), vr-remote tests/session.rs child_count, vr-term tests/leak.rs vr_term_threads, ssh_e2e.rs /proc reads (read only).
- shared home chosen: `vr_core::testutil::procfs` (crates/vr-core/src/testutil.rs, feature `test-util`, already a dev-dependency of vr-ide, vr-remote and vr-term with that feature; the source audits treat `testutil.rs` as test-only). The GUARD-FLAKE helpers move there (one copy), remote_guard.rs imports them.

## Failure cases
- An older thread ends while `/proc/self/task` is listed (newest live thread and its child skipped) in the shared listing: test crates/vr-core/src/testutil.rs::procfs::tests::settled_listing_keeps_the_newest_thread_and_its_child_while_older_threads_end; through remote_guard: remote_guard.rs::remote_guard_child_list_keeps_children_while_threads_end (unchanged).
- Same in vr-remote session.rs `child_count` and vr-term leak.rs `vr_term_threads`: both call the shared `settled_listing` (covered by the test above; no test of their own: leak.rs is one test per binary by design, and a child-spawning test in session.rs would break the fuzz test's `child_count` equality that runs beside it).
- Torn `environ` read across an exec (std::fs::read in several calls stops in the old image): test testutil.rs::procfs::tests::read_once_takes_an_environment_whole_across_an_exec.
- Torn `cmdline` read across an exec: remote_guard.rs::remote_guard_child_list_reads_an_exec_in_one_step (unchanged, now on the shared `cmdline`).
- `askpass_image` pairs this binary's file with the environment of the program the child execs next (fail open: an exemption): test remote_guard.rs::remote_guard_askpass_image_reads_an_exec_in_one_step.
- A live thread's unreadable `children` file or an unlistable folder: still panics in remote_guard (remote_guard_children_check_fails_closed_without_proc_children, unchanged); session.rs and leak.rs panic too (`expect`).
- Listing never settles: union of every read at the bound (unchanged logic, moved).

## Progress (continued)
- 13:04Z code written: `vr_core::testutil::procfs` (read_once, cmdline, environ, Listing, listing, settled_listing with a bound; doc narrowed per the review minor) + 2 unit tests; remote_guard.rs imports them (local Listing/listing/settled_listing/cmdline removed, thin `settled` wrapper keeps the panic/empty policy and the ANSWER bound), new test remote_guard_askpass_image_reads_an_exec_in_one_step with `held_sleep_env`; session.rs child_count and leak.rs vr_term_threads on settled_listing. askpass_image still in the old order for the red run.
- red run started (qa-artifacts/TEST-PROC/red.sh via run-heavy): testutil.rs mutated from backup/testutil.rs.final (environ -> std::fs::read; settled_listing returns its second read).
- 13:28Z red run done (red.log), every new or moved check red on the old read, 2/2 runs each:
```
vr-core procfs run 1: read_once_takes_an_environment_whole_across_an_exec: 38 cut reads ["round 16 read 6: 32768 bytes", "round 26 read 1: 65536 bytes", ...]
                      settled_listing_keeps_the_newest_thread...: 53 of 5000 rounds ["round 126: child listed false, thread listed true", ...]
vr-core procfs run 2: 28 cut reads; 36 of 5000 rounds
remote_guard run 1: remote_guard_askpass_image_reads_an_exec_in_one_step: 15 of 3000 rounds ["round 60: taken for the re-exec 1 times, exec'd true, variable after the exec true", ...]
                    remote_guard_child_list_keeps_children_while_threads_end (on the mutated shared helper): 25 of 5000 rounds
remote_guard run 2: 4 of 3000; 36 of 5000
```
  testutil.rs restored by cp from backup/testutil.rs.final, `cmp` equal ("restored" at the end of red.log). askpass_image was the unchanged old order during the red run (natural red, then fixed).
- fix: askpass_image reads `environ` (one call) before the exe check; carries_askpass reads `environ` (one call); parent_is_ssh_master reads the parent's command line with the shared `cmdline`. rustfmt on the 4 changed files only (testutil.rs differs from backup/testutil.rs.final only by rustfmt's wrap of one line, 834; the green run built after rustfmt).
- green run (green.log, run-heavy, final code; remote_guard.rs `cmp` equal with backup/remote_guard.rs.final):
```
vr-core procfs x3: test result: ok. 2 passed; 0 failed (18.5 s, 18.3 s, 18.4 s)
remote_guard focused (remote_guard_askpass_image + remote_guard_child, 5 tests) x2: ok. 5 passed; 0 failed (37.6 s, 35.6 s)
remote_guard whole: ok. 33 passed; 0 failed; 1 ignored (797.8 s)
vr-remote --test session: ok. 50 passed; 0 failed
vr-term --test leak: ok. 1 passed; 0 failed
guard (cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings): Finished ... guard exit 0
```
- nothing left running: no `sleep 30` / test process of this task (the `sleep 1` processes seen belong to other ai-dev-team shells).
- parts 2, 3, 4 done. Part 1 (ssh_e2e.rs) waits for "FR-BANNER merged — worktree updated". Plan for part 1: the sampler's `fs::read(.../cmdline)` (l.470, 505, 536, 2183) -> `vr_core::testutil::procfs::read_once` / `cmdline` (keeps the Err = gone distinction via read_once), `fs::read(.../environ)` (l.532) -> `read_once`, and the one-shot `/proc/<n>/task` children walk (l.400) -> `settled_listing` (Err = process gone, as now); exec-safe look order (exe/stat before cmdline) where it pairs them.

## Files changed (parts 2-4)
- crates/vr-core/src/testutil.rs: new `pub mod procfs` (feature `test-util` / cfg(test) like the rest of the file): `read_once`, `cmdline`, `environ`, `Listing`, `listing`, `settled_listing(tasks, children, bound)`; doc of `settled_listing` narrowed (part 4, review minor: the >1000-thread multi-`getdents` case where the moved child itself shows in the next read, and two moves in a row can hide it). Tests: `procfs::tests::settled_listing_keeps_the_newest_thread_and_its_child_while_older_threads_end`, `procfs::tests::read_once_takes_an_environment_whole_across_an_exec`.
- crates/vr-ide/tests/remote_guard.rs: local `Listing` / `listing` / `settled_listing` / `cmdline` removed, imported from `vr_core::testutil::procfs`; thin `settled(tasks, children)` keeps the old policy (ANSWER bound; with children an error panics "children: cannot ...", without it reads as empty); `askpass_image` reads environ in one call before its exe check (part 2); `carries_askpass` and `parent_is_ssh_master` use the one-call reads; `held_sleep_env` (held_sleep with env for the exec'd program; held_sleep calls it with none); new test `remote_guard_askpass_image_reads_an_exec_in_one_step`.
- crates/vr-remote/tests/session.rs: `child_count` = `settled_listing(/proc/self/task, true, 5 s).expect(..).pids.len()` (an unreadable `children` file now fails instead of counting 0).
- crates/vr-term/tests/leak.rs: `vr_term_threads` filters a `settled_listing(/proc/self/task, false, T)`.
- Team files: $TEAM_STATE/capabilities.md (GUARD-FLAKE line now GUARD-FLAKE + TEST-PROC), these notes.
- Files to stage: crates/vr-core/src/testutil.rs, crates/vr-ide/tests/remote_guard.rs, crates/vr-remote/tests/session.rs, crates/vr-term/tests/leak.rs (not `dist`).

## Deviations
- Shared home is vr-core's existing `testutil` (not a per-crate test-support module): all three crates already dev-depend on vr-core with `test-util`, so one copy serves them, and ssh_e2e.rs (part 1) too. The source audits (ssh_sources.rs `test_only`) treat `testutil.rs` as test-only, so the module lives inline in that file rather than in a `testutil/` folder.
- `carries_askpass` and `parent_is_ssh_master` (same file, same job, not named in the brief) switched to the shared one-call reads (BASE-16 one helper per job); both one-line changes.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| settled thread/children listing | $TEAM_STATE/capabilities.md (GUARD-FLAKE line), remote_guard.rs | moved GUARD-FLAKE's `settled_listing` to `vr_core::testutil::procfs` (bound as a parameter), not copied |
| one-call cmdline/environ read | capabilities.md, remote_guard.rs `cmdline` | moved and generalised to `read_once(path)`; `cmdline` / `environ` on top |
| shared home across vr-ide, vr-remote, vr-term tests | `grep -rn "vr_core::testutil" crates`, the three Cargo.toml dev-dependencies, ssh_sources.rs `test_only` | `vr_core::testutil` (feature `test-util`, already used by vr-remote/vr-ide/vr-search tests) |
| forked child that execs with a given env | remote_guard.rs `held_sleep` | extended as `held_sleep_env`; `held_sleep` calls it |

## Self-review
- Oracles unchanged: `remote_guard_child_list_keeps_children_while_threads_end`, `remote_guard_child_list_reads_an_exec_in_one_step`, `remote_guard_children_wait_for_a_forked_child_to_exec`, `remote_guard_children_check_fails_closed_without_proc_children` (expected "children: cannot read" still matches: the wrapper panics "children: " + the shared error text "cannot read <file>: <e>"), session.rs `assert_eq!(child_count(), children_before)` and leak.rs `(threads, fds) == (0, 0)` untouched.
- Fail-closed kept or tightened: remote_guard's policy is identical; session.rs `child_count` used `unwrap_or_default` on an unreadable `children` file (counted 0, fail open) and now fails the test; leak.rs `unwrap` as before. A listing that never settles returns the union (more pids, more threads: the equality checks fail, never pass falsely).
- askpass_image order argument: exec swaps environ's image and exe together and only forward; environ is read first (one call: one image), exe after. "exe = this binary" after the read means the read's image was this binary's or an earlier one; for a forked child that earlier one is this process's own start environment (no socket variable: the test asserts it), so the pairing seen in the red run (this binary's file + the new program's variable) cannot happen. Red 15 and 4 of 3000 before, 0 after over 2 focused runs + whole target.
- environ residual (noted in the doc of `environ`): the file binds the image at open, so an exec between open and read reads empty. For `askpass_image` empty = not exempt (fail closed). For `carries_askpass` empty = no variable seen (the one fail-open residue, same as before this task and narrower than the old multi-call read); the spy's env log (SEC-S2-12) covers spawned programs independently. Not closed here: telling "empty because of an exec" from "empty environment" needs `stat` fields 47-52; proposal only.
- Test cost: vr-core procfs tests take ~18 s (5000 settle rounds + 300 exec rounds); the new remote_guard test ~10 s (3000 forks). Whole remote_guard took 797.8 s on this loaded machine (other teams' builds running); no failure.
- The vr-core test `settled_listing_...` runs inside the vr-core lib test binary beside other unit tests; they only add thread churn, and it checks only its own thread and child.

## Out-of-scope issues noticed
- remote_guard.rs `threads()` reads an unlistable `/proc/self/task` as empty (no threads left: fail open in principle); existed before GUARD-FLAKE, kept by the `settled` wrapper. One-line tightening (panic) possible if wanted.
- `listing` skips per-entry `read_dir` errors (`.flatten()`), as GUARD-FLAKE did; never seen on procfs.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: 4 test-code files (testutil.rs is the `test-util` test-helper module); no product code; round 2: ssh_e2e.rs and remote_guard.rs only |
| BASE-3 | pass | red.log: read_once environ test 38/28 cut reads with `std::fs::read`; settled listing test 53/36 misses and remote_guard_child_list_keeps_children_while_threads_end 25/36 misses with a one-shot listing; askpass test 15/4 with the old order; green.log 0 after; round 2 (red2.log): ssh_e2e cmdline test 109/99 torn reads with fs::read, children walk 3/6 of 5000 missed with one listing, carry check 178/186 of 300 on the one-read check; set_up_empty mutation red (green2/green3.log); green3.log 0 after; round 1 (r1/run.log, under 8 `yes`): M1 left_this_image returns at once -> reads_through 2/2, vr-core read_once test, ssh_e2e cmdline-exec test red; M2 start_code condition removed -> reads_through red 2 of 3; M3 set_up_empty false -> empty-environment test red; M4 EACCES -> Ok(false) -> unreadable test red; green under load: askpass x5, procfs x3, cmdline-exec x3 all ok |
| BASE-4 | pass | logs in $TEAM_WS/qa-artifacts/TEST-PROC: red.log, green.log, red2.log, green2.log, green3.log; round 1: r1/run.log, r1/whole.log, r1/guard.log |
| BASE-5 | pass | every cargo run through `$TEAM_BIN/run-heavy.sh` with CARGO_TARGET_DIR=qa-artifacts/TEST-PROC/target |
| BASE-6 | pass | doc comments state the kernel behaviour (listing by position, one read = one image, environ bound at open, exec swaps forward); no history |
| BASE-14 | pass | red and green runs as background tasks via run-heavy; no polling |
| BASE-15 | pass | test children killed and reaped in each round (`end_held`, `kid.kill/wait`) |
| BASE-16 | pass | ## Reuse: GUARD-FLAKE helpers moved to one shared home (`vr_core::testutil::procfs`) and used by remote_guard.rs, session.rs, leak.rs; capabilities.md line updated; round 1: `left_this_image` added to the same module (one copy, used by vr-core, remote_guard.rs, ssh_e2e.rs), capabilities line updated |
| BASE-19 | pass | ## Progress lines with UTC times from the start |
| BASE-24 | pass | no git add/stash/commit/checkout; files to stage listed |
| BASE-25 | pass | green.log: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` guard exit 0; round 1: r1/run.log guard on the final files, guard exit 0 |
| BASE-38 | pass | rustfmt only on the 4 changed files; `git diff --stat` shows only them; round 1: rustfmt on the 3 changed files only |
| BASE-46 | pass | green run built from the final files (remote_guard.rs cmp equal with backup/remote_guard.rs.final; testutil.rs differs from its backup only by the rustfmt wrap made before the green run); round 2: ssh_e2e.rs cmp equal with backup/ssh_e2e.rs.final, remote_guard.rs with backup/remote_guard.rs.final2; round 1: every run built from files cmp equal with r1/*.final |
| BASE-51 | pass | mutations made on testutil.rs after cp to backup/testutil.rs.final, restored by cp, `cmp` equal (red.log ends "restored"); round 2: ssh_e2e.rs mutations from backup/ssh_e2e.rs.final and the set_up_empty mutation from backup/remote_guard.rs.final2, both restored by cp, cmp equal; round 1: M1-M4 each from r1/*.final, restored by cp, cmp equal ("restored" lines and "final files equal" in r1/run.log) |
| BASE-54 | pass | builds and logs only in $TEAM_WS/qa-artifacts/TEST-PROC |
| BASE-56 | pass | moved helpers + a bound parameter, one reordered read, one env parameter on held_sleep; nothing else |
| BASE-35 | pass | USER-13 and USER-21 rows below |
| COST-1 | pass | heavy runs via run-heavy.sh |
| COST-3 | pass | no polling; background tasks announced their end |
| COST-5 | pass | nothing left running: no `sleep 30` or test binary of this task (`pgrep -x sleep` shows only other shells' `sleep 1`); round 1: after both runs `pgrep` finds no `yes`, `sleep 30` or remote_guard binary |
| COST-8 | pass | edits per file with the Edit tool, reads batched |
| COST-9 | pass | same as COST-5 |
| COST-10 | pass | related set: vr-core procfs tests, remote_guard (focused x2 + whole once: shared helpers it depends on moved), session, leak; round 2: ssh_e2e whole, remote_guard askpass focused x2 and whole once (carries_askpass runs in every step check); round 1: askpass x5 + procfs x3 under load, ssh_e2e whole once, remote_guard whole once (r1/whole.log) |
| COST-16 | pass | trimmed outputs in ## Progress |
| COST-26 | pass | only the targets named in the brief plus vr-core's procfs unit tests |
| COST-31 | pass | ## Failure cases and ## Self-review filled |
| COST-39 | pass | no leaked processes |
| USER-13 "vr-ide code is the primary decision maker; anything code can decide deterministically is decided by code." | pass | the settle, the bound and the exec-safe read order are decided by the helpers; no manual judgement |
| USER-21 "tests, notes and test data never name the user's other projects/hosts/accounts; neutral placeholders only." | pass | tests use `sleep 30`, `sh`, `A_PAD`/`Z_MARK`, `/nonexistent/askpass.sock`; notes name only this repo's paths |

n-a: BASE-2, BASE-9, BASE-23, BASE-26, BASE-39, BASE-47, BASE-53 (test helpers only; no contract, API, entry path, schema or stored value changed) · BASE-7 (no commit in this task) · BASE-8, BASE-17, BASE-28 (no dependency change: vr-core test-util was already a dev-dependency) · BASE-10, BASE-11, BASE-12, BASE-13, BASE-18, BASE-20, BASE-21, BASE-22, BASE-27, BASE-29, BASE-30, BASE-31, BASE-32, BASE-33, BASE-34, BASE-36, BASE-37, BASE-40, BASE-41, BASE-42, BASE-43, BASE-44, BASE-45, BASE-48, BASE-49, BASE-50, BASE-52, BASE-55 (no shared tree change, other repo, secrets, rename, removal of a referenced name outside the moved helpers, browser, container, deploy, fake, spec criterion, running-app replay, read-back state, verifier or e2e suite in this test-helper task; no denied step) · COST-2, COST-4, COST-6, COST-7, COST-11, COST-12, COST-13, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-23, COST-24, COST-25, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-38, COST-40 (developer task on test helpers: no suite, audit, e2e, CI, goldens, images, merge, qc, sign-off, review, load loop, batch gate or cost report)


## Round 2 (part 1 + carries_askpass gap), after "FR-BANNER merged" (base d18cea39)
- 13:34Z part 1 written in crates/vr-ide/tests/ssh_e2e.rs: `cmdline_of(n)` = `read_once` (sites: our_procs, procs_in, read_env's identity check, kind_of in the kill-9 case); read_env reads environ with `read_once` first, identity + command line after (exec-safe order, comment); `children(n)` = `settled_listing(/proc/<n>/task, true, SETTLE 200 ms)`, empty when `n` is gone, other errors panic; `Sampler::finish` passes a sampling thread's panic on (it was dropped by `let _ = t.join()`, which would have hidden a fail-closed panic). Tests in `sampler_bookkeeping`: `the_children_walk_keeps_a_child_while_threads_end`, `a_command_line_read_across_an_exec_is_one_program_s`.
- gap test written first against the unchanged one-read `carries_askpass`: remote_guard.rs::remote_guard_askpass_carry_check_reads_through_an_exec (sh with the variable execs sleep with it; every look must see it).
- red run 2 started (red2.sh): ssh_e2e.rs mutated from backup/ssh_e2e.rs.final (cmdline_of -> fs::read; children -> one `listing`).
- 13:35Z red run 2 done (red2.log), 2/2 runs each red:
```
ssh_e2e a_command_line_read_across_an_exec_is_one_program_s (cmdline_of = fs::read): 109 / 99 torn reads, e.g. "round 2 read 5: /bin/sh\0-c\0exec /bin/sleep 30 0 " (old start, cut)
ssh_e2e the_children_walk_keeps_a_child_while_threads_end (children = one listing): 3 / 6 of 5000 rounds missed the child
remote_guard remote_guard_askpass_carry_check_reads_through_an_exec (unchanged carries_askpass): 178 / 186 of 300 rounds had a look without the variable
```
  ssh_e2e.rs restored by cp from backup/ssh_e2e.rs.final, `cmp` equal ("restored" at the end of red2.log).
- Left (next steps): (1) fix carries_askpass in remote_guard.rs: one-call environ read; non-empty -> check; exited -> false; EACCES on a live child -> true (fail closed); empty with stat env_start == env_end != 0 (fields 50/51) -> genuinely empty -> false; otherwise read again every 1 ms until ANSWER, then true (fail closed). (2) green run: ssh_e2e whole target, remote_guard focused askpass tests (+ whole remote_guard once, because carries_askpass runs in every step check), guard. (3) notes: files, self-review, rule table, notes-table.
- 13:36Z carries_askpass fixed (remote_guard.rs): one-call `read_once` of environ; non-empty -> check; exited -> false; EACCES on a live child -> true (fail closed); empty and `set_up_empty` (stat fields 50/51 equal, not 0) -> false; otherwise read again every 1 ms, still empty at ANSWER -> true (fail closed). New `set_up_empty(pid)` + test remote_guard_askpass_carry_check_takes_an_empty_environment_as_none (env_clear child: false within 1 s); its red is a mutation in green2.sh (set_up_empty -> false; copy backup/remote_guard.rs.final2, restored by cp + cmp). green2.sh started: ssh_e2e whole, remote_guard askpass focused x2, guard, mutation. Next: remote_guard whole once (carries_askpass runs in every step check), then notes.
- 13:39Z green run 2 (green2.log): ssh_e2e whole `ok. 15 passed; 0 failed` (42.9 s; the real-sshd cases ran, no SKIP); guard exit 0; mutation set_up_empty -> false: remote_guard_askpass_carry_check_takes_an_empty_environment_as_none red ("an empty environment carries no variable", 5.00 s), restored by cp, cmp equal. But remote_guard_askpass_carry_check_reads_through_an_exec still 4 and 5 of 300 rounds red: root cause found - during an exec, create_elf_tables sets `env_start = env_end = p` before it copies the environment pointers and sets `env_end` last, so `set_up_empty` holds for a moment and the check returned false. Fix: a set-up-empty environment must hold at every look over 10 ms (EMPTY_FOR) before it counts as empty; any non-empty read wins. remote_guard.rs re-copied to backup/remote_guard.rs.final2.
- green run 3 started (green3.sh): remote_guard whole, remote_guard askpass focused x2, guard, set_up_empty mutation again. ssh_e2e.rs unchanged since green run 2.

## Files changed (round 2)
- crates/vr-ide/tests/ssh_e2e.rs (part 1): `cmdline_of(n)` (one-call `read_once`) at our_procs, procs_in, read_env's identity check and kind_of; read_env reads environ with `read_once` before the identity/command-line check (exec-safe order, comment says why); `children(n)` on `settled_listing` (SETTLE 200 ms; empty when `n` is gone, other errors panic); `Sampler::finish` passes a sampler thread's panic on (it used `let _ = t.join()`); tests `sampler_bookkeeping::the_children_walk_keeps_a_child_while_threads_end`, `sampler_bookkeeping::a_command_line_read_across_an_exec_is_one_program_s`.
- crates/vr-ide/tests/remote_guard.rs (gap): `carries_askpass` reads again on an empty environ (see Progress), fails closed on EACCES of a live child and at the ANSWER bound; new `set_up_empty(pid)`; tests `remote_guard_askpass_carry_check_reads_through_an_exec`, `remote_guard_askpass_carry_check_takes_an_empty_environment_as_none`.
- Files to stage (round 2): crates/vr-ide/tests/ssh_e2e.rs, crates/vr-ide/tests/remote_guard.rs (not `dist`).

## Failure cases (round 2)
- A thread of a sampled process ends during the children walk (a live child skipped): ssh_e2e.rs::sampler_bookkeeping::the_children_walk_keeps_a_child_while_threads_end.
- A command line read across an exec joined from two programs (misclassified, or a canary check on bytes no program had): ssh_e2e.rs::sampler_bookkeeping::a_command_line_read_across_an_exec_is_one_program_s.
- The environment read in read_env cut short across an exec: one-call read; a read that spans an exec is dropped by the identity/command-line check after it (exec only forward); covered by the shared `read_once` test (testutil.rs::procfs::tests::read_once_takes_an_environment_whole_across_an_exec).
- A sampler thread panics (fail-closed children read): the panic reaches the test through `Sampler::finish`; n-a for a dedicated test (it needs an unreadable `children` file of a live thread, which procfs does not produce; the code path is `resume_unwind` of the join result).
- carries_askpass: environ empty because the read spans an exec or lands while the new program is set up: remote_guard.rs::remote_guard_askpass_carry_check_reads_through_an_exec; a genuinely empty environment is not reported and not waited for: remote_guard_askpass_carry_check_takes_an_empty_environment_as_none; a live child whose environ is EACCES (not dumpable): counted as carrying (fail closed), n-a for a test (making a direct child non-dumpable needs prctl in the child; the arm is one line).

## Self-review (round 2)
- Oracles unchanged in ssh_e2e (SEC-S2-28/SEC-S2-12 checks, kill-9 case) and remote_guard; only reads changed. ssh_e2e whole green with the real-sshd cases.
- The children walk now panics on an unreadable `children` file of a live process (it skipped it before: fail open); a gone process reads as no children, as before. Bound 200 ms per settle keeps the 1 ms tree scan short; at the bound the union is used.
- carries_askpass: stricter. False only for a non-empty environment without the variable, an exited child, or an environment empty and set up over 10 ms of looks; true on EACCES or at the bound. Cost: a child with an empty environment costs 10 ms per step check.
- Out of scope noticed: crates/vr-remote/tests/common/mod.rs `cmdline(n)` (used by ssh_e2e l.1378, 1381, 2439 and vr-remote e2e targets) still reads with `fs::read`; it reads helpers and masters that do not exec again, so low risk; one-line switch to `read_once` if wanted.

## Round 2 results
- 13:53Z green run 3 (green3.log, final code; remote_guard.rs cmp equal with backup/remote_guard.rs.final2, ssh_e2e.rs cmp equal with backup/ssh_e2e.rs.final):
```
remote_guard whole: ok. 35 passed; 0 failed; 1 ignored (835.6 s)
remote_guard askpass focused (3 tests) x2: ok. 3 passed; 0 failed (8.5 s, 10.5 s)
guard (cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings): guard exit 0
mutation set_up_empty -> false: remote_guard_askpass_carry_check_takes_an_empty_environment_as_none FAILED "an empty environment carries no variable" (5.00 s); restored, cmp equal
```
  with green run 2: ssh_e2e whole ok. 15 passed; 0 failed (ssh_e2e.rs unchanged since).
- nothing left running: no `sleep 30` of this task (`pgrep -x sleep -a | grep -c " 30"` = 0).

## Status
- parts 1-4 and the carries_askpass gap done; DONE TEST-PROC.

## Round 1 (fix round 1: review + qc findings; fresh dev, HEAD 5077869d)
- 14:05Z start: read notes, review_TEST-PROC.md, QC section, qc/run.sh; r0 copies of remote_guard.rs, testutil.rs, ssh_e2e.rs in qa-artifacts/TEST-PROC/r1/*.r0.
- plan: (1) shared `procfs::left_this_image(pid, bound)` (waits until /proc/<pid>/exe is not this process's file: a vfork child shares this image until its exec switches the mm) called before the first look in the four exec tests; (2) `set_up_empty` also requires stat field 26 start_code != 0 (load_elf_binary sets it after create_elf_tables; a fresh mm has 0), EMPTY_FOR dropped; (3) `carries_askpass` -> Result<bool, &str>: Err (unreadable / not set up at the bound) reported as "environment could not be read", still fail closed.
- 14:07Z code written (testutil.rs left_this_image; remote_guard.rs carries_askpass Result + set_up_empty start_code + caller message + 3 tests updated / 1 new; ssh_e2e.rs cmdline test waits for the child's own image); rustfmt on the 3 files. r1/run.sh started via run-heavy (guard first, askpass x5 + procfs x3 + ssh_e2e exec test x3 under 8 yes, mutations M1-M4, ssh_e2e whole, remote_guard whole) -> r1/run.log.
- r1/run.log done (run-heavy stopped the script at its 1800 s cap while it was starting `remote_guard whole`; everything before it finished; no process left: `pgrep` finds no `yes`, `sleep 30` or test binary). `remote_guard whole` rerun alone -> r1/whole.log.

### Per finding (round 1)
1. [major] exec tests looked at the child inside posix_spawn's shared-image window — fixed.
   - Change: new shared `vr_core::testutil::procfs::left_this_image(pid, bound) -> bool` (crates/vr-core/src/testutil.rs): waits (100 µs steps, bounded) until `/proc/<pid>/exe` is no longer this process's file. Why it is exact: `Command::spawn` without `pre_exec` uses posix_spawn (CLONE_VM|CLONE_VFORK); the parent resumes from `exec_mm_release`, before `exec_mmap` sets `tsk->mm`; `exe` is the mm's `exe_file` (set on the new mm before the switch), so a different file means the child's own image. Called before the first look in remote_guard.rs `remote_guard_askpass_carry_check_reads_through_an_exec` and `..._takes_an_empty_environment_as_none` (each asserts it returned true), testutil.rs `read_once_takes_an_environment_whole_across_an_exec` and ssh_e2e.rs `sampler_bookkeeping::a_command_line_read_across_an_exec_is_one_program_s` (a false is a recorded failure "still this image after 5 s"). Chosen over a no-op `pre_exec` (no `unsafe`, one helper for all four). The guard itself needs no change: `children_within` already waits while `not_execed` (exe = this binary and cmdline = own), which is exactly this window.
   - Red (r1/run.log, M1 = `left_this_image` returns true at once, under 8 `yes`): reads_through red 2/2 (remote_guard.rs:5787), vr-core read_once test red 1/1 (testutil.rs:902), ssh_e2e cmdline-exec test red 1/1 (ssh_e2e.rs:2643); restored by cp, cmp equal. qc's run.log is the natural red (5/5 and 1/5).
   - Green under load (8 `yes` started and killed by PID in run.sh): `cargo test -p vr-ide --test remote_guard askpass` x5 `ok. 5 passed; 0 failed` (71.8, 77.1, 88.4, 147.4, 101.9 s); `cargo test -p vr-core --features test-util procfs` x3 `ok. 2 passed; 0 failed` (67.6, 60.2, 60.3 s); ssh_e2e cmdline-exec test x3 `ok. 1 passed`.
2. [minor] carries_askpass read "set up and empty" during the envp copy after a >10 ms stall — fixed.
   - Change: `EMPTY_FOR` dropped; `set_up_empty` also needs `/proc/<pid>/stat` field 26 `start_code` (index 23 after ") ") not 0. Kernel logic (fs/binfmt_elf.c `load_elf_binary`, 6.8): a new mm from `mm_alloc` is zeroed; `create_elf_tables` sets `mm->env_end = mm->env_start = p`, copies envp, then `mm->env_end = p`; only after `create_elf_tables` returns does `load_elf_binary` assign `mm->start_code`. `proc_pid_stat` prints `start_code` before `env_start`/`env_end`, so a non-zero `start_code` read means the later-read bounds are final (no stall length changes that; the stores are by the exec'ing task in program order, x86 TSO here). A not-inspectable process shows start_code 1 but bounds 0 -> false. `carries_askpass` now: non-empty -> check; exited -> Ok(false); EACCES -> Err; set_up_empty -> Ok(false); bound -> Err; else read again in 1 ms.
   - Red: M2 (start_code condition removed, i.e. the bare env bounds check) under load: reads_through red 2 of 3 runs (remote_guard.rs:5787); M3 (set_up_empty -> false): `..._takes_an_empty_environment_as_none` red at :5821 after 5.00 s (Err at the bound instead of Ok(false)); both restored by cp, cmp equal.
   - Green under load: the askpass x5 runs above (reads_through and empty-environment tests in each).
3. [note] EACCES branch reported "carried an askpass variable" — fixed.
   - Change: `carries_askpass(pid) -> Result<bool, String>`; Err("its environment cannot be read: <e>") on EACCES of a live child, Err("its environment read empty for 5s") at the bound. The step check reports Err as "a child process's askpass variables cannot be checked (<why>): pid <pid>: <argv>" and Ok(true) as before ("carried an askpass variable"); both still fail closed (anything but Ok(false) is reported unless ssh master / re-exec, as before). New test `remote_guard_askpass_carry_check_fails_closed_on_an_unreadable_environment` (pid 1, whose environ is EACCES for a non-root user; it prints "skipped" and returns if pid 1's environ is not denied, e.g. a container where the test owns pid 1).
   - Red: M4 (EACCES arm -> Ok(false)) red at remote_guard.rs:5841; restored by cp, cmp equal.
   - Green: in each askpass run above (5 passed = 4 old + this one).

### Other runs (round 1)
```
guard (cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings) on the final files: Finished ... guard exit 0
ssh_e2e whole (no load): test result: ok. 15 passed; 0 failed (76.7 s)
final files cmp equal to r1/*.final after every mutation
```

## New states (round 1)
- `left_this_image` wait (test-only): bounded by its `bound` (5 s / ANSWER); a child that never execs or dies returns false and the test reports it (no hang). No quit/cancel/writer cases: it only reads `/proc`.
- `carries_askpass` Err path: no new loop; the old 1 ms read loop with the same ANSWER bound; Err is reported, never dropped.

## Files changed (round 1)
- crates/vr-core/src/testutil.rs: `procfs::left_this_image`; read_once test waits for it.
- crates/vr-ide/tests/remote_guard.rs: import; `carries_askpass` -> Result, `set_up_empty` with start_code, `EMPTY_FOR` gone; step check message for Err; two askpass tests wait for `left_this_image`; new test `remote_guard_askpass_carry_check_fails_closed_on_an_unreadable_environment`.
- crates/vr-ide/tests/ssh_e2e.rs: import; cmdline-exec test waits for `left_this_image`.
- Team files: $TEAM_STATE/capabilities.md (TEST-PROC line: left_this_image, carries_askpass Result + start_code), these notes.
- Files to stage: crates/vr-core/src/testutil.rs, crates/vr-ide/tests/remote_guard.rs, crates/vr-ide/tests/ssh_e2e.rs (not `dist`).

## Self-review (round 1)
- No oracle weakened: the four exec tests keep their assertions; they now start looking where the guard itself looks (after the exec switched the image) and additionally fail if that never happens. `carries_askpass` is stricter: Ok(false) only for a non-empty environment without the variable, an exited child, or a fully loaded image with empty bounds; Err (reported) otherwise.
- Behaviour change: an empty-environment child now answers in one look instead of after 10 ms of looks.
- Residual: `set_up_empty` reasons from the ELF loader; a non-ELF binfmt (none used by the guard's programs: sh, sleep, ssh, this binary are ELF; scripts go through binfmt_script to an ELF interpreter) would never set start_code and so read as not set up -> Err at the bound (fail closed, not open).
- remote_guard whole (r1/whole.log, alone, no load, files cmp equal with r1/*.final): `test result: ok. 36 passed; 0 failed; 1 ignored` (812.3 s). Nothing left running (`pgrep`: no `yes`, `sleep 30` or test binary).

## Status (round 1)
- findings 1, 2, 3 fixed; DONE TEST-PROC r1.
