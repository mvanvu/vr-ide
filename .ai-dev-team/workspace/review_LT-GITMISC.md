# Review LT-GITMISC (c20bff43 on team/lt-gitmisc, base 02838a8b)

## Findings

[minor] crates/vr-remote/src/git.rs:147-149 — server errno compared with the client's own errno numbers
Scenario: `RpcError::Io.kind` is the server's errno, and the server is always Linux (`builds.rs` TRIPLES: x86_64/aarch64 linux-musl). `Errno::LOOP` / `Errno::NAMETOOLONG` are the client's native values. On a client that is not Linux (vr-window has macOS code; ELOOP = 62, ENAMETOOLONG = 63 there), a server link loop (40) is taken as an error that may pass. It is retried `RETRY_TRIES` times and then shown as a failure, not as "cannot be resolved". Linux 62/63 (ETIME/ENOSR) would be taken as final. The retries are bounded and the end state is the same "no marks", so no user-visible behavior changes today. CI and release are Linux only, so this is `uncertain` for a shipped build.
Fix: compare against the Linux wire numbers (`const SERVER_ELOOP: u8 = 40; const SERVER_ENAMETOOLONG: u8 = 36;`, with a comment saying the helper runs on Linux), or map ELOOP / ENAMETOOLONG on the server to a typed `RpcError`.

No blocker or major findings.

### Check results
1. **Callers of `relative` / `canonical_lenient`.** The only callers are `diff.rs:35` (`line_changes`) and `blame.rs:91` (`blame_buffer`, which serves inline and column blame). Status does not use them.
   - Marks: an `Io`/`Timeout` error goes through `retryable`, then `retry_later`, which is bounded by `RETRY_TRIES`. Marks are removed on failure, so stale marks never show.
   - Inline blame: `None`, retried within the same bound.
   - Column blame (`file_blame_arrived`): one "blame failed" notice with the real error. Before the change it said "outside repo", which was wrong. This path was never auto-retried, which is the existing design and not this diff.
   - The worker caches only `Ok` (`worker.rs:452-456`). The remote canon cache stores successes only.
   - A missing folder still keeps its names (the `gone/new.txt` assertion). Local `canonicalize_with` never returns `Err`, so the local path is unchanged.
   - Discovery already used `?`.
2. **Which errors are final and which are retried.** The server's `rpc_io` maps ENOENT to `NotFound`, EACCES/EPERM to `Denied` and ENOTDIR to `NotDir`. These typed variants are still answers, so none of them is retried. A link-count overflow is ELOOP (`resolve.rs:352`). ENAMETOOLONG is final. Everything else (EIO, ESTALE, ENOTCONN on a dead mount, an unknown errno) is retried. That is correct for errors that may pass, and harmless for the rare one that lasts, because the retries are bounded and end in "no marks", never in a wrong final answer.
3. **Blame test oracle.** The loop at `blame_column_tests.rs:531-540` keeps writing to `.git` about every 300 ms until the column shows. A product that kills or drops the running blame on each new ask therefore never shows the column within any bound. The M-busy mutation failed at 60.29 s with "the column never appeared". The oracle is a liveness check and still holds. The extra cost is a 60 s red instead of 12 s.
4. **EMFILE and spawn cost.** The evidence is enough to close both.
   - The EMFILE cause is the per-user inotify instance limit (128). `hold_inotify.py` reproduces it deterministically, the fd peak was 1 381 of about 1 M, and there is no per-test leak: in the loaded run of 76 tests the peak was 10 test instances.
   - Fork cost is about 0.34 ms against a git call of about 11 ms. The guidance "at most 2 parallel 32-thread processes" belongs in the leader's decisions or profile.
5. **Proposed row.** It is worth doing at `minor` severity (performance only, low priority).
   - Dropping `head()` from `ahead_behind` saves 2 of the 6 git calls per `.git` change, and each call is a round trip on a remote. Detached and unborn HEAD still give `None` (git exits 128 on `@{upstream}` / `rev-list`). The bounded-retry test in `remote_git_tests.rs` must count `symbolic-ref` = tries, as the developer says.
   - `is_parent_repo_of` (`repo.rs:143-151`) is `minor`, because it affects a label only and a successful discovery leaves the root's canonical form in the remote canon cache. Fix it in the same row: discovery already holds the canonical start, so `Repo` can keep it and `is_parent_repo_of` needs no second lookup. That removes the call along with its "compare as given" fallback.
6. **D-NOAI-15 / USER-21.** No task ids or history wording in the added lines. Test data is neutral. The commit author is `mvanvu`, with no AI trailer.

## Files read
- diff 02838a8b..c20bff43 (5 files)
- $TEAM_WS/04_dev_LT-GITMISC.md
- crates/vr-git/src/repo.rs (136-170, 213-243, 299-318)
- crates/vr-git/src/exec.rs (112-117)
- crates/vr-git/src/diff.rs (34-35)
- crates/vr-git/src/blame.rs (80-100)
- crates/vr-git/src/worker.rs (grep: cache insert)
- crates/vr-ide/src/git.rs (1060-1110, 1660-1770, 2359-2400)
- crates/vr-ide/src/blame_column_tests.rs (495-547)
- crates/vr-remote/src/git.rs (279-303)
- crates/vr-server/src/dispatch.rs (280-296)
- crates/vr-server/src/fs_read.rs (270-325)
- crates/vr-server/src/resolve.rs (111-131, grep: MAX_LINKS)
- crates/vr-remote/src/builds.rs (grep: TRIPLES)
- .github/workflows (grep: runs-on)
- $TEAM_WS/decisions.md (D-LT-1)

## Rule check LT-GITMISC
| Rule | Result | Evidence |
|---|---|---|
| LOST-UPDATE / final-answer class | pass | A failed folder lookup is now an `Err`, never `OutsideRepo` or "cannot be resolved". Real answers (missing folder, NotFound/NotDir/Denied/BadPath/OutsideRoot, ELOOP, ENAMETOOLONG) stay answers. Errors are never cached (`worker.rs` caches only `Ok`; the remote canon cache stores successes only). |
| LIFE | pass | No new thread, timer or cached value in product code. The retries reuse the bounded `retry_later` (`RETRY_TRIES` = 3). |
| Oracle strength | pass | (a) M-lenient is red; (b) is red on the base (`5 -> Ok(None)`). The busy-folder oracle keeps writing until the column shows (M-busy red at 60.29 s). The speed bound of the other-tab test is kept. |
| BASE-16 | pass | Reuses `Recorder::failing`, `WAIT`, `retryable`/`RETRY_TRIES` and `rustix::io::Errno` (already a vr-remote dependency). Nothing duplicated. |
| BASE-32 | pass | The LT-GIT decision (dbe075d5: Timeout/Io retried) holds: new errors are `GitError::Io`/`Timeout`. LT-GITDISC (a failed lookup is an error, not "no repo") is extended to `relative`. D-LT-1 is not touched. |
| COST-31 | pass | The Failure cases in the notes match the diff: (a), (b), caching, final answers kept, bounded retry and load runs each have a test or a measurement. |
| D-NOAI-15 / USER-21 | pass | No ids or history wording in code, tests or comments. No private names. |

APPROVED

## Quick pass 1 re-check

Diff: `31caaa9d` (crates/vr-remote/src/git.rs, `unresolvable`).

No findings. The errno finding (minor, git.rs:147-149) is closed.

- **Finding closed.** `unresolvable` now matches `*kind` against `LINUX_ELOOP = 40` and `LINUX_ENAMETOOLONG = 36`, with a comment saying the server's errno values are Linux ones. The client's `rustix::io::Errno` import is gone from git.rs, so a non-Linux client now reads a server ELOOP the same way a Linux client does.
- **Constants are right.** The helper is built only for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` (`builds.rs:17` TRIPLES). Both use the asm-generic errno table, where ELOOP = 40 and ENAMETOOLONG = 36. Both values fit in the wire `u8`.
- **How the server fills `kind`.** `vr-proto/src/msg.rs:420` has `Io { kind: u8, msg }`. `vr-server/src/dispatch.rs:281-293` `rpc_io` maps the typed errnos (NOENT, ACCESS/PERM, NOTDIR, ISDIR, EXIST). Every other errno goes out as `kind: e.raw_os_error()` narrowed with `u8::try_from`, or 0 if it does not fit. So `kind` really is the server's raw Linux errno. The other server sites send either `kind: 0` (Stream drop, git runner, watch, pty, conn, fs_read encode) or `Errno::XDEV.raw_os_error()` (`fs_write.rs:921`), which are also server-native Linux values. ELOOP from the link-count overflow (`resolve.rs:352`) reaches the client as 40.
- **Other client sites.** Note only: vr-remote has no other site that compares `RpcError::Io.kind` with a client-side `Errno`. `session.rs:805`, `fs.rs:128` and `error.rs:316` match `Io { .. }` without reading `kind`. The `rustix::io::Errno` uses in `fetch.rs:282/395/397/419` and `ssh/process.rs:151` check the results of the client's own local syscalls (`openat`/`mkdirat`/`waitid`), so client-native values are correct there.
- **Tests.** `tests/git.rs:540-543` already sends `Io { kind: 40 }` and expects `Ok(None)`. The log shows 104 + 20 passed and exit 0 (`qa-artifacts/LT-GITMISC/qp/test.log`). Note only: kind 36 has no case. Adding `Io { kind: 36, .. }` to the same `answers` array would pin it, but this is optional.

## Rule check LT-GITMISC

| Rule | Result | Evidence |
|---|---|---|
| Errno finding (review_LT-GITMISC.md, minor, git.rs:147-149) | pass | Now compared with the Linux wire values 40/36. The server sends a raw Linux errno (`dispatch.rs:288-292`), and the only build targets are linux-musl (`builds.rs:17`). |
| BASE-16 | pass | Two local constants in the one function that reads them. vr-proto has no errno constants to reuse, and rustix `Errno` is the client's native table, so using it here was the bug. Nothing is duplicated. |
| USER-21 | pass | The comment and commit message use neutral wording, with no private project, host or account names. The author is `mvanvu`, with no AI trailer. |

APPROVED
