# Review T3 (team) — code + security

Commit `71c50cf` (worktree team-t3). Targeted run: `cargo test -p vr-ide --lib team` → 37 passed, 0 failed.

## Files read
| File | Status |
|---|---|
| crates/vr-ide/build.rs | read |
| crates/vr-ide/src/ai/team.rs | read |
| crates/vr-ide/src/ai/team_manifest.rs | read |
| crates/vr-ide/src/ai/team_tests.rs | skimmed (test names vs notes, seams) |
| crates/vr-ide/src/ai/mod.rs | read |
| crates/vr-ide/src/main.rs | read |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-ide/Cargo.toml | read |
| Cargo.lock | skipped — lockfile, one line (`sha2` already in the lock) |

## Findings

[major] crates/vr-ide/src/ai/team_manifest.rs:101-104 (called from build.rs:23) — any untracked file in the tree fails the build, ignored files included
Scenario: T1b adds `assets/team/.gitignore` for `__pycache__/` and `*.pyc` because importing the guard creates `assets/team/vr-team/hooks/__pycache__/`. `check-team.py` sets `dont_write_bytecode`, but any other import does not (pytest, `python3 -c 'import ...'`, an editor tool). Vim's `.leader-guard.py.swp` has the same effect while the file is open. The new entry changes the tree's mtime, so `rerun-if-changed` re-runs build.rs. `walk_dir` then finds `hooks/__pycache__/leader-guard.cpython-312.pyc`, which is not in the git map, and panics with "not tracked by git". From then on every `cargo build`/`cargo test` of the workspace fails until someone deletes the file by hand. Git already ignores the file, so nothing tells the developer it is there.
Fix (expected behaviour): with a git index, embed exactly the tracked set. Skip an untracked file that git ignores (`git ls-files -o -i --exclude-standard -z -- .`, one extra call) without a word, or with a `cargo:warning`. Keep failing only on an untracked file that git does not ignore (a forgotten `git add`). In the no-git fallback, skip `__pycache__/` dirs and `*.pyc` files too. Add a test: put an ignored `__pycache__/x.pyc` into a seeded tree, the walk passes and leaves it out. Put a non-ignored untracked file in, the walk still fails.

[minor] crates/vr-ide/src/main.rs:118 / team.rs:620-655 — the /proc scan runs on the main thread before the UI appears
Scenario: `<state>/team` exists, so every start reads `/proc/<pid>/cmdline` for every process. If one process is stuck in D state holding its mmap lock (a hung NFS or FUSE page fault), the `read` blocks and vr-ide never opens. This is the same thing that makes `ps` hang. On a normal machine the scan costs a few ms per few hundred processes. Every error is handled (nothing panics, the result is only logged), so the only risk to start is a hang.
Fix: run `cleanup_at_start` on a detached thread. This keeps SEC-T7: it still runs only at start, and it never removes the current hash, so this process's own team sessions cannot lose their dir.

[minor] crates/vr-ide/build.rs:18-20 — a change to the exec bit alone is not re-embedded (the notes say so)
Scenario: after `git update-index --chmod=+x` or `chmod +x` on a team script, an incremental build keeps the old 0400 mode and the old hash. The written copy then refuses to run that script directly (`Permission denied`) until something else in the tree changes or the developer runs `cargo clean -p vr-ide`.
Fix: also emit `cargo:rerun-if-changed=<git rev-parse --git-path index>`. Write the blobs through `write_if_changed` instead of `remove_dir_all` plus rewrite, so a re-run that changes nothing does not recompile vr-ide.

[minor] crates/vr-ide/src/ai/team.rs:713-714 — cleanup can delete another build's copy between its `ensure` and its claude exec (the notes list this as a residual risk)
Scenario: vr-ide build A (hash H_A) returns from `ensure` and is about to spawn claude. Build B starts in those milliseconds, scans /proc, sees no `--plugin-dir` naming H_A and removes it. A's team session then starts with a `--plugin-dir` that does not exist, so it runs without the guard or the skills, or claude errors out. The threat model's out-of-scope clause covers a hostile process of the same uid, not this harmless race. It only happens when two different builds start at the same moment, and the next start rewrites the dir, so the impact is low.
Fix (T4a may own it): `ensure` takes `flock(LOCK_SH)` on `<state>/team/.lock` and holds it until the child has exec'ed. Cleanup takes `LOCK_EX|LOCK_NB` and skips the whole pass when the lock is busy.

[minor] crates/vr-ide/src/ai/team.rs:249, 334, 349 — after a symlink refusal, the user has no path to act on
Scenario: the brief accepts the deviation "symlink anywhere → refuse". But the notice prints the literal `<state>/team/…`, not the real path. The team then stays refused at every start until the user finds the link and removes it. Renaming the hash dir aside would be safe (renameat does not follow anything inside the dir) and would recover on its own.
Fix: put the real absolute path in `TeamError::Symlink`. Otherwise move the hash dir aside when the link is below `<h>`, and refuse only for `<state>`/`team` themselves.

Checked with nothing found: O_NOFOLLOW/O_DIRECTORY/AT_SYMLINK_NOFOLLOW on every create, open, rename and delete below `<state>`. The only path-based calls are `create_private_dir`, `statat` and `open` of the state dir itself, all above the root. Both lost-race outcomes are correct (winner valid → use it; winner bad → move it aside once and retry once, then `Unverified`). Files and dirs are fsync'ed before the rename and the parent after it. A plain-rename fallback can never replace a non-empty `<h>`. `remove_tree` gives the dir u+w before emptying it, checks the uid on dirs and unlinks symlinks without following them. Unreadable cmdlines are handled correctly: own uid → incomplete, so nothing is removed; another user's → skipped. The `--plugin-dir=<x>` form is parsed. The hash is deterministic (sorted, length-prefixed, versioned). build.rs makes no network calls. The no-git fallback warns, and an empty `ls-files` (tarball inside another repo) also falls back. `place_audit` LOCAL_STATE: team.rs uses only vr-ide's own state dir with its own root checks, and team_manifest.rs is build/test-only, so the addition is justified. The TOCTOU between check and claude read is accepted: the copy is owned by the uid and set 0400/0500, so only a same-uid process can change it, and the threat model scopes that out.

## Rule check T3
| Rule | Status | Evidence |
|---|---|---|
| SEC-T1 | pass | team.rs `dir_flags()` (O_NOFOLLOW\|O_DIRECTORY), `statat(..SYMLINK_NOFOLLOW)` before every open, `openat`/`mkdirat`/`renameat_with`/`unlinkat` on dirfds (install 451-509, remove_tree 560-578, move_aside 544-556); symlinked `team`, `<h>`, plugin dir or file → refused (tests team_symlink_*) |
| SEC-T2 | pass | open_state 150-172 (absolute, NOFOLLOW, fstat owner + `&0o022`), open_team 179-204 (mkdirat 0700, same check before each use); tests relative/group-writable/other-owner |
| SEC-T3 | pass | hash = 16 hex of SHA-256 over sorted manifest (team_manifest.rs:127-139, team.rs:64); bad copy → `renameat` NOREPLACE to `<h>.bad-<secs>-<pid>-<rand>` (name per plan re-review); nothing written in place; test keeps the old inode |
| SEC-T4 | pass | verify_dir 297-392: exact set (extra file/dir, missing, non-regular), owner, mode `&0o7777`, size + full byte compare through a NOFOLLOW fd with an ino re-check; CLAUDE_WRITES empty |
| SEC-T5 | pass | `.tmp-<pid>-<rand>` 0700, fsync, verify, NOREPLACE rename; EEXIST/ENOTEMPTY → re-verify theirs, aside + retry once, then Unverified (ensure_with 118-133); write error removes the temp; stale temp removed only when its pid is dead |
| SEC-T6 | pass | modes 0400/0500 from the build manifest (git `100755`); dirs set 0500 bottom-up before the rename (write_dir 529-530, install 461); fallback to disk modes only without git, with a warning |
| SEC-T7 | pass (minor findings 2, 4) | called once in main.rs after the panic hook; never removes the current hash; removes only when `complete` and no cmdline component names it; unreadable own-uid /proc entry → keep all; other users skipped; `--plugin-dir=` parsed; fd-based removal limited to `<state>/team` |
| SEC-T16 | pass | strace in the notes: no writes into the copy; `CLAUDE_WRITES = &[]` pinned by a test |
| AC-T4 | pass | read-only copy + aside/refuse tests |
| AC-T5 | pass | team_scripts_run_from_the_written_copy |
| BASE / COST | pass | notes have commands, red proofs (red.log, restored), rule compliance; scope addition (place_audit) explained |

## Verdict
CHANGES_REQUESTED — one major (an ignored `__pycache__` or editor swap file in `assets/team/vr-team` breaks every build).

## Round 1 re-check
Diff: `git diff 6234471` in worktree team-t3 (build.rs, team_manifest.rs, team.rs, team_tests.rs, main.rs — all read; team_tests.rs checked by test name against the notes). Targeted run: `cargo test -p vr-ide --lib team` → 47 passed, 0 failed.

| # | Earlier finding | Status |
|---|---|---|
| 1 | [major] ignored untracked file breaks the build | fixed. `git_index` reads the tracked set (`ls-files -s -z`) and the ignored untracked files (`ls-files -o -i --exclude-standard -z`). Without `--directory`, git lists the files under an ignored `__pycache__/` one by one, so the walk goes into the dir and skips each file (team_manifest.rs:185-191), and build.rs emits a warning for each. A file that is not ignored still fails ("not tracked by git"). A tracked file missing on disk still fails. The no-git fallback skips `__pycache__/` and `*.pyc`. The embedded set equals the tracked set. Real-repo test plus e2e in r1/e2e.log. |
| 2 | [minor] /proc scan on the main thread | fixed. Detached `team-cleanup` thread; main.rs drops the handle. A quit in the middle of a removal leaves an old dir, which the next start finishes. |
| 3 | [minor] exec-bit change not re-embedded | fixed. `rerun-if-changed=<git rev-parse --git-path index>`; a relative result is joined to the tree. Blobs and `team_content.rs` are written only when changed; stale `<i>.bin` files are removed. Accepted cost: every index refresh re-runs build.rs and cargo re-invokes rustc for vr-ide (about 3 s incremental, measured in the notes). |
| 4 | [minor] cleanup race between builds | fixed. `.lock` is opened with `openat` on the team dirfd, O_NOFOLLOW\|O_CLOEXEC\|O_NOCTTY, created 0600, then checked by fstat to be a regular file of the euid. Cleanup tries the exclusive lock without blocking, skips its pass when the lock is busy, and calls `running()` only after taking it (team.rs:845-850). `ensure_locked` takes the lock shared, retrying every 10 ms for at most 2 s, then returns `Busy`. `.lock` is classified Other, so cleanup never removes it. |
| 5 | [minor] placeholder path in the symlink notice | fixed. `shown_path` gives the real `<state_dir>/team/<rel>` at every Symlink site, the lock included. |

**Deadlock check.** There is one lock. Cleanup never blocks: try-lock, else skip. A launch waits at most 2 s. Shared holders coexist, and `ensure` never calls `cleanup`. So no wait cycle exists, inside one process (the cleanup thread against the main thread) or across processes. `flock` belongs to the open file description, so the lock taken by the cleanup thread and the one taken by `ensure` conflict correctly inside one process.

**T4a contract.** It is sound. `spawn_command` in portable-pty 0.9 goes through `std::process::Command`, and the child holds the inherited lock fd until its pre-exec fd cleanup and then `execve`. T4a should drop the `TeamLock` only after `spawn_command` returns. The window left between the child closing fds and `execve` is microseconds, while a cleanup scan takes milliseconds, so it is not reachable in practice. Notes for T4a, not findings:
- `ensure_locked` can sleep up to 2 s, so call it off the UI thread, or accept the stall.
- Never store the `TeamLock` in the session. Holding it longer is harmless, but cleanup then never runs.

### New finding
[minor] crates/vr-ide/src/ai/team.rs:845-850 — a hung /proc scan keeps the exclusive lock, so every team launch on the machine returns `Busy` until that vr-ide exits
Scenario: a process of the same user is stuck in D state with its memory lock held (a hung NFS or FUSE page fault). Its cmdline `read` in `running()` blocks while the cleanup thread holds the exclusive lock. Every `ensure_locked`, in this vr-ide and in any other, waits 2 s and returns `Busy`, until the vr-ide that is stuck in cleanup quits. Start no longer hangs and no data is at risk, but the team cannot start for as long as the stuck process lives. The notes say "never waits forever", which is true for one wait, but the `Busy` repeats indefinitely.
Fix: give the scan a deadline. Run `running_plugin_dirs` on a worker thread and wait for it with `recv_timeout(~1.5 s)` while holding the lock. On timeout, drop the lock and skip the pass; the stuck worker owns no lock fd. Test: inject a `running` closure that sleeps past the deadline; cleanup returns with nothing removed, and a following `ensure_locked` succeeds.

### Rule check T3 (round 1)
| Rule | Status | Evidence |
|---|---|---|
| SEC-T1 | pass | `.lock` goes through the dirfd with O_NOFOLLOW; real paths in notices; the earlier walk is unchanged |
| SEC-T2 | pass | unchanged; the lock file is checked for owner and type |
| SEC-T3 | pass | unchanged |
| SEC-T4 | pass | embedded set = tracked set; ignored files never reach the copy |
| SEC-T5 | pass | unchanged; the lost-race path runs under the shared lock |
| SEC-T6 | pass | exec bits from git, re-embedded on index change |
| SEC-T7 | pass | /proc read under the exclusive lock; a busy lock skips the pass; start thread (new minor finding above: bounding the scan) |
| SEC-T16 | pass | unchanged |

## Verdict (round 1)
APPROVED. All five earlier findings are fixed. One new minor finding (the scan deadline) is left to the leader to decide; it does not block.
