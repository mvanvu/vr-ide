# CI2 sec_s2_28 sampler: "Helper environment never tried"
## Progress
- start: worktree ci2 at 7746948b; copy of the test in qa-artifacts/CI2/ssh_e2e.rs.orig; base build started (check.log, build-base.log).
- instrumented sampler (inst.bin: per-sample trace of every find and environ read), loop.sh = N runs x 2 workers on CPUs 0-3 with busy loops, COLORTERM unset. Trial shows the helper's PTY fork before exec sampled as Helper (cmdlines vr-server, then -bash). Batch before-inst running.
- before-inst: 100 runs, 0 failed; 4 helpers in 7 runs: every 4th one is the helper's PTY fork (comm vr-server-req, parent = helper, one command line), found once, environment refused. 45 forks in 100 runs, 3 of their environment reads landed on the exec (same=false, command line already "-bash"). CI = both at once. Next: gap.bin (sleep between find and environ read, helpers only) to widen the window; orig.bin = unchanged test.
- REPRODUCED (before-gap-inst, 1 of 50, log 1-21.log): the fork found 12337.2606 with the helper's command line; 8 ms later the environ read gave 310 bytes and the process was already "-bash" (same=false) so the answer was dropped as another program's; no later scan found it (its helper was ended by the test, the shell with it). Env stays Unread, kind stays Helper -> the CI message.
- Fix plan: Sample.passed (last read found the program gone) + Sample.crossed (those bytes, now checked for canary/askpass variables); the "never tried" rule exempts only a helper's fork: one command line = its sampled parent helper's, parent's environment tried, passed. Unit tests in sampler_bookkeeping first, red, then fix.
- unit red (red-unit.log): 2 new tests red with the CI message; fix applied; copy qa-artifacts/CI2/ssh_e2e.rs.fixed
- mutants (mutants.log): canary-env, askpass-env (sshd SetEnv), helper-never-read (even with passed=true) red in the sweep; unit mutants red except unit-any-parent -> case added, rerun mutants2.log. Then batches origgap/fixedgap (gap 4 ms), orig/fixed.
- before-gap 7/60 failed (all the CI message); after-gap (fixedgap.bin, 100 runs) in after-gap/. Running: fixed.bin natural 60 runs (after/), then whole ssh_e2e, then guard (final.log)
- mutants2.log: all 5 unit mutants red. after-gap 0/100 failed with the race hit 9 times; after 0/60; whole ssh_e2e 19/19; guard exit 0. after-slot (same load through run-heavy) running.

## Files
crates/vr-ide/tests/ssh_e2e.rs

(`dist` in the worktree is the link that was there before; not part of the change.)

## Root cause (proven)
The process is not a real helper: it is the helper's fork on its way to a terminal's shell (`vr-server/src/pty.rs`,
`Command` with `pre_exec`, so std forks; thread name `vr-server-req`, parent = the helper). Until its `exec` it has the
helper's command line, so the sampler records it as `Helper`. Path to `Unread`:
1. a scan reads the fork's command line (`vr-server --stdio`), kind Helper;
2. before `read_env`'s check after the environ read, the fork has become `-bash` (or has ended): `same` is false, the
   answer is dropped and "the next scan reads again";
3. the test ends that connection at once (kill of the master, or Disconnect), the shell dies before the next scan: no
   later find corrects kind or environment. A helper always counts as unread -> the CI message.
Evidence: before-gap-inst/1-21.log, pid 3647935: found 12337.2606; read at 12337.2688 `got=310 bytes same=false
cmd_now="-bash" exe=/usr/bin/bash`; no later find. It matches the CI line: 4 helpers instead of 3, and the unread one
has a single command line; in 100 traced runs all 300 real helpers also had their launch shell's command line and all 7
extra ones were such forks with a single one.
Inference, not observed: the CI process itself left no trace, so its identity rests on this match.

## Product defect or leak: none found
- The fork is the normal way to start a terminal; its `/proc` environment is the helper's own memory, copied.
- The helper refuses the read with EACCES, and so does its fork (45 forks in 100 runs: 42 refused on the first read).
- The shell's environment (310 bytes) that crossed a read held no canary and no askpass variable.

## What is relaxed, and what covers it
No longer required to be read: a `Helper` sample for which ALL hold: (a) its only command line ever is the one of its
parent; (b) that parent is itself a sampled helper whose environment was read or refused; (c) the last read found
the process past that program (ended, or another program after an exec). `sample_problems` -> `passing_fork`.
Why no leak can hide there: `environ` of a fork before its exec is a copy of the parent helper's; the parent keeps its
requirement, and its launch shell's environment (the helper's, passed on by exec) is checked as Server.
What the fork runs next: found by a later scan it is a Server sample, checked as before; gone before that, there was
nothing to read in the old check either (it turned red without having looked at a byte).
Stricter than before: bytes read across an exec or an end were thrown away for EVERY kind; they are now kept (`crossed`)
and checked for canaries and askpass variables. In after-gap 5 of the 9 excused forks had their shell's 310 bytes checked
this way.
Residual limit: in the other 4 of 9 no bytes came back, so that one short shell's environment was not seen. The same
shells of the other connections are read in the run.
Still red: a real helper never read (even when each read misses it), a fork of an unread helper, a fork still running the
helper's program without an answer, a process that ran something else before, a helper with any other parent. That
includes a fork first found after its helper died (reparented): it fails closed, and was not seen in any run.
No tolerance, count, time or retry was raised.

## Counts (CPUs 0-3, 8 busy loops, 2 test processes, COLORTERM unset)
| Batch | Test file | Gap added between find and read | Runs | Failed |
|---|---|---|---|---|
| before-inst | original + trace | none | 100 | 0 |
| before-gap-inst | original + trace | 1.5 ms | 50 | 1 (CI message) |
| before-gap | original | 4 ms | 60 | 7 (all the CI message) |
| after-gap | fixed | 4 ms | 100 | 0 (race hit 9 times, printed as EXCUSED) |
| after | fixed, as delivered | none | 60 | 0 |
| after-slot | fixed, as delivered, through run-heavy | none | 50 | 0 |
The unamplified race is too rare to show here (0 of 100), so `after` alone proves no regression, not the fix; the fix is
proven by before-gap against after-gap and by the unit tests. The gap is a sleep in the sampler for helpers only; it
widens the window and changes no process.

## Tests added (`sampler_bookkeeping`)
- a_helper_s_fork_gone_before_its_environment_is_read_is_no_unread_helper (red before: the CI message, red-unit.log)
- a_secret_in_a_helper_s_environment_is_reported (red before for "gone on": the bytes were dropped)
- a_helper_never_read_is_reported (keeps the strict cases; red by the mutants below)

## Mutants (mutants.log, mutants2.log; files restored by cp + cmp)
- sshd `SetEnv LEAK=<canary>` (reaches the helper through its launch shell): sweep red, "Server environment holds ...".
- sshd `SetEnv VR_IDE_ASKPASS_SOCK=...`: sweep red, "Server has askpass variables".
- helper environment never read, even when marked as passed: sweep red, 3 x "Helper environment never tried".
- the same two leaks straight in a Helper's environment: a_secret_in_a_helper_s_environment_is_reported.
- crossed bytes dropped; each of the conditions `passed`, parent read, parent match, one command line removed: unit red.

## Commands run + result
```
cargo check --workspace --all-targets (base tree)            exit 0
cargo test -p vr-ide --test ssh_e2e -- --nocapture           ok. 19 passed; 0 failed (whole.log, COLORTERM unset, no SKIP)
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings    exit 0 (guard.log)
```

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| one-call /proc reads, identity, bounded wait | testutil::procfs, vr-remote tests common | reused read_once, proc_of, wait_for, cmdline_of |
| a child with a known environment | ssh_e2e.rs (KillOnDrop, program) | program() reused; Kid added (needs identity, command line, reaping) |

## Failure cases
Written after the diagnosis, before the fix's code was final; not before the first test (deviation from COST-31's order).
- timing under load: test a_helper_s_fork_gone_before_its_environment_is_read_is_no_unread_helper (built from fixed process states, no timing)
- a weaker check that misses a leak: test a_helper_never_read_is_reported, a_secret_in_a_helper_s_environment_is_reported, and the mutants
- pid reused between find and read: bytes of another process are not kept (`now.is_none_or(|p| p == s.proc)`); no test, a pid cannot be reused on demand
- n-a: client, API and file cases (test-only bookkeeping)

## Deviations
- The load batches before after-slot ran `loop.sh` directly, as the brief allows for repeat runs, but COST-25 wants load
  generators inside a run-heavy slot; after-slot repeats the acceptance batch that way.

## Out-of-scope issues noticed
- The askpass rule "seen in two scans" uses scan numbers from two threads, so two finds of one moment could count as
  two. Not seen in any run; not changed.

## Self-review
- correctness: `passed` is set on every read attempt and reset on a new command line; a late find of the old one reads again. ok
- edge cases: reparented fork and pid reuse above. ok
- tests: every new condition has a mutant that turns a test red. ok
- maintainability: one closure and two fields, no new option; module docs updated. ok
- security: the check's reach is compared in "What is relaxed"; canaries only as the existing test constants. ok
- performance: one environment copy per crossed exec. ok

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status`: only crates/vr-ide/tests/ssh_e2e.rs (and the given `dist`) |
| BASE-3 | pass | red-unit.log, before-gap |
| BASE-4 | pass | Commands section |
| BASE-5 | pass | builds, whole test and clippy through run-heavy.sh; repeat runs direct as the brief allows |
| BASE-6 | pass | English comments of at most 3 lines, no history |
| BASE-9 | pass | the secret check keeps its reach: "What is relaxed" |
| BASE-14 | pass | long runs as background tasks, no polling |
| BASE-15 | pass | loop.sh ends only its own busy loops in its trap |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes created before the first change, progress lines |
| BASE-21 | pass | logs hold only the test's fixed canaries |
| BASE-25 | pass | `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings` exit 0, guard.log |
| BASE-37 | pass | the failing test itself replayed under load, before and after |
| BASE-38 | pass | rustfmt on the changed file only |
| BASE-46 | pass | after, after-gap, whole and guard ran after the last change to the test file |
| BASE-51 | pass | ssh_e2e.rs.orig / .fixed and common.rs.orig, cmp equal after the mutants |
| BASE-54 | pass | all output in qa-artifacts/CI2 |
| BASE-56 | pass | no option or setting; the kept bytes close what the excuse would open |
| COST-1 | pass | run-heavy.sh for cargo |
| COST-3 | pass | no polling |
| COST-5 | pass | pgrep for e2s-/e2w-/CI2 processes after the last batch: none left |
| COST-8 | pass | edits and builds batched in scripts |
| COST-10 | pass | the whole ssh_e2e binary, the only file changed |
| COST-13 | pass | scripts in qa-artifacts/CI2 |
| COST-16 | pass | logs in files, summaries read |
| COST-23 | pass | every batch under 10 minutes |
| COST-25 | pass | after-slot through run-heavy, 8 loops on 4 CPUs, stopped by trap; earlier batches: see Deviations |
| COST-26 | pass | one test binary, at most 2 processes |
| COST-31 | pass | Failure cases (order: see its first line) and Self-review |
| COST-39 | pass | same pgrep as COST-5 |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | the excuse is decided in `passing_fork` from process facts |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | diff and notes hold none |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | n-a | nothing removed |
| USER-24 "fix CI at the root, not one red per push — before pushing a CI fix, run the full CI test command with --no-fail-fast under CI-like conditions (shallow process tree, CI CPU count) and fix every red it shows." | pass | root cause above; related binary green, 4 CPUs under load; the full command is the leader's at the merge check |
| USER-30 "before a push run ci (fast), then read master's last CI; a red CI blocks the leader's own pushes and becomes the top board row; the fixing push first runs ci (tests) under a CI-like env (COLORTERM unset) and fixes every red in one round." | pass | COLORTERM unset in every run here; the push part is the leader's |

n-a: BASE-2, BASE-23, BASE-26, BASE-39, BASE-44, BASE-47, BASE-53 (no contract, entry path, rewrite, schema, fake or shown value changed) · BASE-7, BASE-24 (no commit or index change) · BASE-8, BASE-17 (no dependency or toolchain change) · BASE-10 (merged into COST-26) · BASE-11, BASE-13 (own worktree, nothing of others deleted) · BASE-12, BASE-28, BASE-33, BASE-40, BASE-41, BASE-43, BASE-48, BASE-49 (no other repository, system or account) · BASE-18 (no sub-agent) · BASE-20, BASE-22 (nothing removed, no shared name added) · BASE-27, BASE-30, BASE-31, BASE-42 (no shared data, container or runner setting) · BASE-29 (no browser) · BASE-32 (no decision in the brief) · BASE-34 (no step blocked) · BASE-35, BASE-45, BASE-52 (leader records) · BASE-36 (one app) · BASE-50 (verifier rule) · BASE-55 (no screen) · COST-2, COST-6, COST-7, COST-11, COST-15, COST-17, COST-19, COST-20, COST-21, COST-24 (no UI, qc, e2e suite, golden or audit work) · COST-4, COST-9 (merged into other rules) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-18 (no full run) · COST-28 (no unrelated flake) · COST-30 (reviewer) · COST-37 (sccache as given) · COST-38 (tests ran in this task as the brief asks) · USER-5, USER-25 (no key, no user doc) · design_taste, REAL, EASE, GOLDEN (no UI change)

## Status
- after-slot 0/50 failed; test file equals ssh_e2e.rs.fixed; nothing left running.
DONE CI2
