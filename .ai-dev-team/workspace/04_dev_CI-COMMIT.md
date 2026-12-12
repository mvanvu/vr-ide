# CI-COMMIT CI red: cleanup commit_wait_ends_at_stop test

Worktree `.worktrees/ci-commit`, branch `team/ci-commit`, base master 277087f6.

- Files changed: `crates/vr-ide/src/cleanup/tests.rs` (the `committed` helper only, +13 / -7). No product file changed (`crates/vr-ide/src/cleanup/probe.rs` untouched).
- Tests added: none; the existing helper used by `cleanup::tests::commit_wait_ends_at_stop_and_a_stopped_commit_returns_at_once` and `cleanup::tests::commit_fs_commits_a_folder_and_never_blocks_on_a_fifo` was changed.
- Commands run + result: see Evidence. cargo check / cargo test: **not-run** — no Rust toolchain in this environment (`run-heavy.sh cargo ...` → `ionice: failed to execute cargo: No such file or directory`; no `cargo` or `rustc` under `/` nor `~/.cargo`, `~/.rustup`).
- Deviations from the plan: not committed — the guard hook denied `git add` (BASE-24: only the leader stages and commits). The change is left unstaged in the worktree.
- Out-of-scope issues noticed: none.

## Progress
- Read `crates/vr-ide/src/cleanup/probe.rs` (`commit_fs`, `recv_unless_stopped`, `COMMITTING`) and the `committed` helper in `crates/vr-ide/src/cleanup/tests.rs`.
- CI log (run 48529557876): vr-ide lib binary started 10:57:41.4; `commit_wait_ends_at_stop...` FAILED at 10:57:52.34; `commit_fs_commits_a_folder_and_never_blocks_on_a_fifo` (the other test that commits a real folder through `committed`, 30 s wait) passed at 10:57:53.20, 0.86 s later.
- Env difference: local `/tmp` is tmpfs (`findmnt -T /tmp` → tmpfs; syncfs returns in 0.00 s); the CI runner's `/tmp` is on the ext4 root disk that the workspace build and the parallel test run keep writing to, so a `syncfs` there flushes all of that file system's dirty data.
- Measured syncfs on ext4 (local NVMe) via a ctypes script (`$TEAM_WS/qa-artifacts/CI-COMMIT/syncfs_time.py`): idle 0.33 s; with a concurrent writer 3.39 s — over the old 2 s retry window even on a fast local disk.
- Fixed the helper; toolchain missing, so compile and test not run.

## Root cause
`commit_fs` lets one commit run at a time (process-wide `COMMITTING`); a caller that finds one in flight gets `false` at once. The `committed` test helper retried 200 x 10 ms = 2 s. In the lib test binary two tests commit a real temp folder at the same time (and any lib test that runs a removal with `Cleanup::default()` → `SysProbes` commits too). On the CI runner the other commit's `syncfs` on the busy ext4 temp disk held the slot longer than 2 s, so every retry returned `false` and the assertion "a commit without Stop still runs" fired. The CI timestamps fit: the other committing test finished 0.86 s after the failure, i.e. its syncfs ran about 2.9 s or more.

Product defect? No. The single-flight skip is the documented, reviewed behaviour (`COMMIT_WAIT` doc: a slower commit goes on alone and the reading may then miss part of what was freed); a user's reading behaves exactly as designed. The defect was the test's assumption that a syncfs always finishes within 2 s, true only on a tmpfs `/tmp`.

## Fix
`committed` now retries until `wait` (30 s in both callers) has passed instead of a fixed 200 tries, with the same 10 ms pause and the same `commit_fs` call; doc comment says why.

### Bound change and why the oracle is not loosened (for reviewer sign-off)
The retry window grew from 2 s to the call's `wait` (30 s). What the test checks is unchanged:
- "With Stop set it returns at once": unchanged assertion (`!commit_fs(.., &stopped)` and elapsed < 1 s), not routed through `committed`.
- "A later commit without Stop still runs": still asserted. The defect this catches is a stopped call that poisons later commits (leaves `COMMITTING` set, or otherwise never lets a commit through). A leaked slot never frees, so the helper still returns `false` → red, after 30 s instead of 2 s. A commit that cannot finish at all (syncfs fails, thread never answers) also stays red.
- Stop during a wait ends within a slice, value / wait end / gone sender: unchanged assertions on `recv_unless_stopped`, not touched.
- Only class tolerated longer: another commit legitimately in flight. The old helper already tolerated it (for 2 s); the new one waits for it to finish, which is the case the helper exists for.
- Passing case costs nothing extra (first call returns `true`); only the failing case takes up to 30 s.

## Evidence
```
$ gh run view 48529557876 --log-failed | grep ...
10:57:41.4066113Z Running unittests src/lib.rs (... vr_ide-25b6e3a37f6d728b)
10:57:52.3423787Z test cleanup::tests::commit_wait_ends_at_stop_and_a_stopped_commit_returns_at_once ... FAILED
10:57:53.1999867Z test cleanup::tests::commit_fs_commits_a_folder_and_never_blocks_on_a_fifo ... ok

$ findmnt -T /tmp -o TARGET,FSTYPE        → /tmp tmpfs  (local)
$ python3 -I syncfs_time.py /tmp           → syncfs(/tmp) = 0 in 0.00 s
$ python3 -I syncfs_time.py <ext4 dir>     → = 0 in 0.33 s
# with a concurrent 10 GB dd writer on the same ext4 file system:
$ python3 -I syncfs_time.py <ext4 dir>     → = 0 in 3.39 s
$ python3 -I syncfs_time.py <ext4 dir>     → = 0 in 0.57 s

$ CARGO_TARGET_DIR=$TEAM_WS/qa-artifacts/CI-COMMIT/target $TEAM_BIN/run-heavy.sh cargo test -p vr-ide --lib --no-run cleanup::tests::commit_
ionice: failed to execute cargo: No such file or directory
```
The dd test file was removed after the run; nothing left running.

## Tests for the gate
- `cleanup::tests::commit_wait_ends_at_stop_and_a_stopped_commit_returns_at_once` — Stop returns at once, a later commit without Stop still runs (now tolerant of a busy commit slot up to 30 s), Stop ends a long wait within a slice.
- `cleanup::tests::commit_fs_commits_a_folder_and_never_blocks_on_a_fifo` — same helper change.
- Suggested extra CI-like check at the gate: run these two with `TMPDIR` on an ext4 folder while a writer fills it, e.g. `dd if=/dev/zero of=<ext4>/dirty bs=64M count=160 &` then `TMPDIR=<ext4> cargo test -p vr-ide --lib cleanup::tests::commit_` (old helper red, new helper green expected).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| retry around a busy commit slot | `crates/vr-ide/src/cleanup/tests.rs` `committed` | reused and changed in place |
| commit and stop-slice logic | `probe::commit_fs`, `probe::recv_unless_stopped`, `probe::STOP_SLICE` | reused, unchanged |

## Failure cases
- Timing assumptions under load: fixed — `crates/vr-ide/src/cleanup/tests.rs::committed` retries for the call's `wait`, not 2 s; covered by `cleanup::tests::commit_wait_ends_at_stop_and_a_stopped_commit_returns_at_once` and `cleanup::tests::commit_fs_commits_a_folder_and_never_blocks_on_a_fifo` (not-run here: no toolchain).
- Test-binary env differences CI vs local: identified — tmpfs `/tmp` locally vs ext4 on the runner; the helper no longer depends on it.
- A stopped commit leaking the slot: still red (helper gives up after `wait`), see bound note.
- Client/server/file-write cases: n-a — test-only change, no product code, no data written.

## Self-review
- Diff is the helper only; same imports (`Instant`, `Duration`, `probe`) already in the file; lines under 100 chars; loop returns on both paths.
- Not compiled (no toolchain) — `unverified: tree not compiled since the helper edit`.

## Rule compliance
unverified: tree not compiled since the helper edit (no Rust toolchain in this environment).

| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git diff --stat`: only crates/vr-ide/src/cleanup/tests.rs, 13+/7- |
| BASE-3 | fail | red seen on CI run 48529557876 and cause reproduced at syscall level (syncfs 3.39 s > 2 s); green not proven: cargo not available |
| BASE-4 | fail | no related-test / check output possible: `ionice: failed to execute cargo: No such file or directory` |
| BASE-5 | pass | the one cargo attempt went through `$TEAM_BIN/run-heavy.sh`; dd writer waited for and its file removed |
| BASE-6 | pass | new doc comment on `committed` states the invariant (slot may be busy for seconds), no history words |
| BASE-14 | pass | dd run in a subshell and `wait`ed in the same command |
| BASE-15 | pass | only my own dd process, waited for |
| BASE-16 | pass | Reuse table above |
| BASE-19 | pass | notes file created before the edit, progress lines added |
| BASE-24 | pass | `git add` denied by the guard hook; not routed around, change left unstaged |
| BASE-34 | pass | denied `git add` reported, not retried another way; denied profile read not retried |
| BASE-35 | pass | USER-20 / USER-21 rows below |
| BASE-37 | pass | runtime cause replayed: syncfs timing script on ext4 with a writer (3.39 s) |
| BASE-51 | pass | `crates/vr-ide/src/cleanup/tests.rs` copied to `$TEAM_WS/qa-artifacts/CI-COMMIT/orig/tests.rs` before the edit; experiments were outside the repo (script + dd file in qa-artifacts, file removed) |
| BASE-54 | pass | all scratch under `$TEAM_WS/qa-artifacts/CI-COMMIT/` |
| COST-1 | pass | cargo only through run-heavy.sh |
| COST-5 | pass | nothing left running (dd waited for) |
| COST-7 | pass | `gh run view --log-failed` + grep, python ctypes script instead of a build |
| COST-13 | pass | `$TEAM_WS/qa-artifacts/CI-COMMIT/syncfs_time.py` |
| COST-16 | pass | trimmed output in Evidence |
| COST-23 | pass | progress lines per step |
| COST-31 | pass | Failure cases and Self-review sections above |
| COST-38 | pass | Tests for the gate section lists both tests |
| USER-20 "Rust builds never run in parallel and never per task; one queued cargo check; the single failing test through run-heavy at most a few times" | pass | one run-heavy attempt only (failed: no cargo); nothing run in parallel |
| USER-21 "README, docs, code comments, tests, test data, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | comment and notes use neutral wording only ("a CI runner", "<ext4 dir>") |

n-a: BASE-2 (no contract change) · BASE-7 (no commit in this task: leader commits) · BASE-8, BASE-28 (no dependency change) · BASE-9, BASE-21, BASE-41 (no security surface, no secrets) · BASE-10, BASE-26, BASE-27, BASE-30, BASE-42, BASE-44, BASE-46 (no test run possible / no shared test data or fakes touched) · BASE-11, BASE-13, BASE-17, BASE-50 (no files moved, no shared env or toolchain changed) · BASE-12 (no other repository) · BASE-18 (no sub-agents) · BASE-20 (nothing removed) · BASE-22 (no new names) · BASE-23 (no entry path) · BASE-25 (guard not run: brief says "if you run it", no toolchain; leader gate runs it) · BASE-29, BASE-40 (no browser, no outward writes) · BASE-31 (no containers) · BASE-32 (decision "Stop and quit never wait for a commit" untouched) · BASE-33, BASE-36, BASE-39, BASE-43, BASE-45, BASE-47, BASE-48, BASE-49, BASE-52, BASE-53, BASE-55 (no deploy, schema, spec, stored value, access or e2e in a test-helper fix) · BASE-38 (no formatter available; hand-formatted in rustfmt style) · COST-2, COST-3, COST-4, COST-6, COST-8, COST-9, COST-10, COST-11, COST-12, COST-14, COST-15, COST-17, COST-18, COST-19, COST-20, COST-21, COST-22, COST-24, COST-25, COST-26, COST-27, COST-28, COST-29, COST-30, COST-32, COST-33, COST-34, COST-35, COST-36, COST-37, COST-39, COST-40 (leader, qc, review, UI, e2e, golden or build-sharing duties not exercised by a one-helper test fix with no toolchain) · LIFE-1, LIFE-2, LIFE-3, LIFE-4, LIFE-5, LIFE-6, LIFE-7, LIFE-8, LIFE-9, LIFE-10, LIFE-11 (the fix does not change how cleanup removes data; test helper only)
