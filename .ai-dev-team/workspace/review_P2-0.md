# Review P2-0: orch runtime wiring + riders (F1 shim, F8 prune_logs, USER-8 cleanup_worktree)

Reviewer: dev-team reviewer (read-only). Branch team/p2-0 (f7c04c7, master merged), `git diff master...HEAD`.

## Verdict: CHANGES_REQUESTED

Counts: 0 blocker, 1 major, 2 medium, 4 minor/nit.

## Tests run
- `run-heavy.sh cargo test -p vr-ide --lib -- orch:: place_audit cli::tests app` with CARGO_TARGET_DIR=<wt>/target-rev:
  `test result: ok. 239 passed; 0 failed; 4 ignored` (4.67 s). Merge check: master is already merged, no conflicts.
- `cargo check -p vr-ide --no-default-features` (to check the signal-hook change): see the addendum at the end.
- target-rev deleted afterwards. No shim or sleeper processes left running. Nothing staged in the worktree.

## Findings

### F1 (major, SEC-O8 still partly open): background processes outlive a run that ends normally, and nothing then ties them to vr-ide
`orch/shim.rs:269` and `orch/watchdog.rs:340`. When the direct child exits, the shim forwards the exit code and exits right away. It sends no SIGKILL to its group. `Supervised::finish` sends the group SIGKILL only when vr-ide asked for a stop (`kill_requested`). So a supervised command that leaves a process behind and exits with code 0 (for example `sh -c 'sleep 300 & exit 0'`, a test that forks a helper server, or a build script that spawns something) leaves that process running in the old group. The process has no shim, no PDEATHSIG, no wall limit and no stall check. It keeps writing to the heavy log, and it survives a later SIGKILL of vr-ide. This is the same "grandchild outlives vr-ide" class that review_P2-5 F1 opened. The shim doc ("nothing of the run outlives vr-ide") and the SEC-O8 pass claim in the notes do not hold for this path. The existing tests cover only the parent-killed and wall-limit paths.
Fix: in `Supervised::finish`, always send `signal_group(pid, KILL)` after the `WNOWAIT` wait has seen the leader exit and before reaping it. The zombie shim still holds the pgid at that point, so the signal cannot reach a reused group. The shim's own pgid is then the only process-group target. Add a test: `sh -c 'sleep 300 & echo $!; exit 0'` under the shim → exit code 0, and the sleeper is gone within 5 s.

### F2 (medium, USER-8): `cleanup_worktree` can be pointed at `_integration` or at a submodule
`orch/runtime.rs:473-476`.
(a) The `_integration` refusal compares `path.file_name()`. For a path that ends in `..` (for example `wt/_integration/src/..`), `file_name()` is `None`, so the refusal is skipped. The `.git` file and the is-dir checks then pass on the resolved directory, and `_integration/target` gets deleted.
(b) "Has a `.git` file" does not mean "is a linked worktree". A submodule checkout also has a `.git` file (`gitdir: ../.git/modules/x`). A submodule inside the main worktree would pass, and its ignored build folders would be deleted.
Fix: `fs::canonicalize(path)` first, or refuse any path whose components are not all `Normal`/`RootDir`. Run the `_integration` check on the canonical name. Then confirm that the path is a linked worktree from git: run `git -C <p> rev-parse --absolute-git-dir --git-common-dir` (with the same `GIT_*` scrubbing) and require the git dir to equal `<common>/worktrees/<name>`. Test both cases.

### F3 (medium, tick cost): the owner's board reload takes a blocking flock on the UI thread
`orch/runtime.rs:273` → `BoardStore::reload` → `store.rs:694` `flock(LockExclusive)`, called every `BOARDS_EVERY` (2 s) for each board on the orchestrator. Nothing blocks on every frame (event drain and watchdog tick are cheap; the probe is one stat every 5 s). This lock, though, has no upper bound on its wait. Once P2-7 tool handlers or a peer hold the workspace lock during a long write, the event loop freezes for that whole time. Each reload also reads both board files, hashes them and may render (write) the markdown on the UI thread. The same applies to `Orchestrator::start` (reconcile writes, prune_logs, server bind) the first time it runs.
Fix: for the periodic reload, use `NonBlockingLockExclusive` and skip the pass on `WOULDBLOCK`, and gate it on the json/md mtime and size (or move the reload to a worker thread that sends a revision event). Taking the lock with a blocking call on start is acceptable once, but say so in a comment.

### F4 (minor): a second instance never takes over after the first one exits
`orch/runtime.rs:126` and `step` (`:354`). A viewer keeps its role until the root changes, even after the lock holder has exited. Its tabs then stay on the prose path for the rest of the session. AC-O12 does not ask for a takeover, so this is minor.
Fix (or record it as a decision): on the `PROBE_EVERY` interval, a viewer retries `OrchestratorLock::try_acquire`. If it gets the lock, it restarts as orchestrator, which reconciles first, and posts one notice.

### F5 (minor): whether a command is the shim is decided by the program path
`orch/watchdog.rs:127`. `Shim::is_shim` means "program == /proc/self/exe". Any later spawn of vr-ide itself through the watchdog would silently lose PDEATHSIG, and a shim command spawned some other way would get a PDEATHSIG that kills the shim before it can kill its group.
Fix: carry the choice explicitly, for example `SpawnOpts { shim: bool }` set by `Watchdog::command`, or a dedicated `spawn_shimmed`.

### F6 (minor, USER-8 scope): only the build output is cleaned
The rider says "delete the worktree's build output and the worktree". `cleanup_worktree` covers only the build output, and nothing calls it yet. If removing the worktree and calling this after each merge are deferred to P2-12, record that hand-off in the task row or in decisions.md so USER-8 is not marked done.

### F7 (nit): a comment now sits on the wrong block
`main.rs:36`. The "team MCP bridge" comment now sits above the `orch_shim` dispatch. Move it down to the `mcp_bridge` block and give the shim block its own one-line comment.

## Checked and fine
- Lock lifetime: the lock is held in `Arc`, and the owner boards' clones are dropped before the `lock` field. `Drop` stops the server, then runs `dog.shutdown(2 s)`, and the lock is released last. The lock fd is opened with `O_CLOEXEC`, so children never inherit it. A second instance is a viewer: read-only stores, no reconcile, no server, no heavy. Tests cover this.
- Remote windows: `step` refuses `remote` before any filesystem call. A window that turns remote stops the runtime, and the socket is removed. `place_audit` rows were added.
- MCP server: the socket is unlinked in `McpServer::drop`. On a panic, main unwinds (the hook returns), so `App` drops. After a SIGKILL, `clear_stale` handles the stale socket on the next start.
- Shim startup race: the watchdog pre_exec checks the ppid. The shim opens its pidfd on the parent and only then checks `getppid() == parent`, so a dead or reused parent ends with exit code 125. If the parent dies after that, the pidfd becomes readable and the 100 ms ppid poll also catches it. The shim is the group leader and kills only its own pgid. The SIGTERM flag keeps the grace even if vr-ide dies mid-stop. The wall limit gives exit code 124. Exit codes are passed through (128+sig, 127/126). The command is run directly from argv: no shell, PATH lookup, `TEST_ARGV_ENV` stripped. The child gets PDEATHSIG from the shim's own thread.
- F8 `prune_logs`: a log whose owner pid is alive and not ours is kept, and so is a name with no pid. A reused pid only keeps the log longer, which errs on the safe side. Our own pid falls through to the `busy` check.
- `git_ignored`: `GIT_*` variables scrubbed, fsmonitor off. I confirmed that `check-ignore` reports a directory that contains tracked files as *not* ignored (scratch repo with `/build/` in .gitignore and tracked `build/keep.txt`: exit 1), so tracked content is safe. The final path component is checked with symlink_metadata twice, and `remove_dir_all` does not follow symlinks.
- signal-hook made non-optional: the change only adds a dependency (same pinned workspace version, unix target). The default build and clippy are green per the notes.

## Addendum
- `run-heavy.sh cargo check -p vr-ide --no-default-features` → `Finished dev profile` (34.7 s), so the signal-hook change causes no build fallout. target-rev deleted; the only pgrep match was my own shell; worktree status clean.

## Round 1 (commit 38ba527)

Verdict: APPROVED (code). The test run is still pending: run-heavy was queued behind both slots (held by p2-8a clippy and t10b team_content) when this was written. The background job deletes target-rev itself when it finishes. Coordinator: confirm with the developer's evidence (180 passed, 0 failed, 4 ignored, 5 runs in a row) or run it again.

- F1 fixed. `Supervised::finish` (watchdog.rs) always sends SIGKILL to the group after the WNOWAIT wait and before `child.wait`. The zombie leader still holds the pgid, and the ECHILD path sends no signal. `Exit.killed` still means a requested stop. New test `a_run_that_exits_normally_leaves_no_background_process`. This now applies to every child the watchdog spawns, which is the intended behaviour.
- F2 fixed. `cleanup_worktree(repo, path)` checks, in order: absolute path, only RootDir/Normal components, the path itself not a symlink, canonicalize, `_integration` on the canonical name, a `.git` file, then git `rev-parse --path-format=absolute` (GIT_* scrubbed): toplevel == wt, common == canon(repo/.git), git dir parent == common/worktrees. Submodules (modules/) and worktrees of another repo fail. Tests cover `..`, a submodule and another repo.
- F3 fixed. `try_reload` takes the flock non-blocking and returns false on WOULDBLOCK. flock locks an open file description, so tool threads in the same process do conflict with it. Boards whose stamps have not changed are skipped. Test: with the lock held, the tick returns in under 1 s.
- F4 fixed. Every PROBE_EVERY a viewer tries the lock and restarts through `start_with` (reconcile, then server), with one notice. Test included.
- F5 fixed. The `Shimmed` newtype plus `spawn_shimmed` (no PDEATHSIG); `spawn` always sets PDEATHSIG. `is_shim` is removed, and heavy uses `spawn_shimmed`.
- F7 fixed (main.rs comments).
- Flake (a) is correct. /dev/null is opened inside pre_exec after the fd-3/4 dup2 loop, so it gets fd 5 or higher; `open` and `close` are async-signal-safe and the path is a static C string.
- Flake (b): the diagnosis is correct. A child forked by another thread holds a copy of the lock fd (opened with O_CLOEXEC) until it calls exec. The retry loops are confined to test helpers (`owner()`, store `lock()`, the takeover loop). In production this only delays a takeover by one probe interval.
- Not a finding: F6 moved to P2-8b as a rider (vr-git-write).

New:
- R1-1 (minor, runtime.rs tick): the stamp saved after a successful `try_reload` is read after the workspace lock is dropped. A writer that commits between `sync_locked` and that read gets its stamp recorded without being loaded, and the change stays invisible until the files change again. Fix: record the stamp taken *before* `try_reload` (or have `try_reload` return the stamp it read under the lock). A markdown the reload rendered then costs one more cheap reload on the next pass. This can be fixed in a later round; it does not block.

## Quick pass (commit 38f0abf)

Verdict: APPROVED.
- R1-1 fixed. The stamp is taken before `try_reload` and saved on success, so a write that lands after the lock is released differs on the next pass. A markdown the reload rendered costs at most one more cheap reload. The test `a_write_right_after_a_reload_is_seen_on_the_next_pass` writes the edit through a `#[cfg(test)]` hook placed in the gap after the reload.
- Path bug fixed. `markdown_path()` is relative to the repo (`<team>/workspace/<md>`), so the old `file_stamp(&b.markdown_path())` was resolved against the process cwd and always came back None. The markdown stamp therefore never changed, and prose edits were skipped whenever the json was unchanged. `board_stamp(repo, b)` now joins `repo` and takes the json from the same folder as the markdown.
- No regression: `run-heavy cargo test -p vr-ide --lib -- orch:: place_audit cli::tests` on 38f0abf → `test result: ok. 181 passed; 0 failed; 4 ignored`. target-rev deleted. (The FAILED run from round 1, 180/1, was taken from the worktree while the developer was still editing it, before this commit.)

## Shim test re-exec fix (team/p2-7-fix b3c85fe, orch/shim.rs)

Verdict: APPROVED (code read only; no test run asked for or done).
- Only reachable in tests: `Shim::current()` sets `test_entry: cfg!(test)`. The call to `wrap_test_entry` is behind `#[cfg(test)]`, and both `wrap_test_entry` and `shim_entry` live in `#[cfg(test)] mod tests`. A release binary contains no code that reads `VR_IDE_ORCH_SHIM_TEST_ARGV*`, so a variable set by an attacker can neither change the argv nor trigger the re-exec. The production `orch-shim` path takes its argv only from the command line (`ShimArgs::parse`).
- Nothing leaks into production: the only test-related code in a release build is the strip loop in `run`, which removes any variable whose name starts with the prefix from the command's environment. Its only effect is that a user's variable with that odd name does not reach the command. That is harmless and matches the old `env_remove`. A name that is not UTF-8 is kept (`to_str()`), which is also harmless because nothing reads it.
- The fix is right: one variable per argument, passed as OsString with no encoding, so the earlier UTF-8 `expect` is gone as well. Each string stays under MAX_ARG_STRLEN (128 KiB), and the total (argv plus env, about 2 x 252 KB in the new test) stays well under ARG_MAX. Empty arguments and arguments containing `=` or control characters pass through unchanged. The new test checks the count and the total length, and checks that no `VR_IDE_ORCH_SHIM_TEST_ARGV*` variable reaches the command (grep -c = 0).
