# Review FU-RLOCK — cross-window lock for ssh-recent / remote-recent (code + file-handling security)

Scope: commit 2408b69 in .worktrees/fu-rlock (recent.rs, remote_recent.rs, ssh/tests.rs, remote_connect_tests.rs).

## Findings

[major] crates/vr-ide/tests/remote_guard.rs:79-88 (`OWN_STATE`), checked at :1487 — the new `remote-recent.lock` breaks the Home-layout guard tests
Scenario: in `Layout::Home` the state folder is one of `Machine::own`. A remote window records its workspace on connect (`remote/mod.rs:1008`, `session.rs:594`, `app_workspace.rs:358` → `remote_recent::record` → `with_lock`), which now creates `<state>/remote-recent.lock`. `Sweep::overlap` reports every new top-level name that is not exactly in `OWN_STATE` (`top == *n`). `remote-recent.lock` is not in the list, so the check reports `created …/remote-recent.lock` and the Home-layout tests (`Machine::new(Layout::Home)` at :2578, :2631, :3761, :3920, :3994, :4054) fail at the batch gate. The notes list `remote_connect_tests.rs` as the only listing that had to change, and miss this one.
Fix: add `"remote-recent.lock"` to `OWN_STATE` with a comment ("the lock of the recent remote list, ssh/remote_recent.rs"). The temp file is renamed away before any snapshot, so it does not need an entry. Then run `cargo test -p vr-ide --test remote_guard` at the gate.

## Checked, no finding
- Read under lock: `record` and `remove_target` in both lists call `load` inside `with_lock`. The only unlocked reads are display loads, the unrecordable-entry return, and the no-op forget pre-check, and none of them is followed by a write. Only `store` calls `write_records`, and only from inside a lock. Tests call it directly only while they hold the lock themselves or have no contender. So the fixed `.<name>.tmp` never has two writers. An old build without the lock uses `.<name>.<pid>.tmp`, so the names do not collide.
- One lock at a time: forget runs the two lists one after the other. No closure calls out, waits for the user or takes the other lock.
- LIFE: the lock is an `flock` on the open file, released on drop, on panic unwind and by the kernel when the process dies. A lock file left by a dead process does not block anything. A stopped holder costs at most `LOCK_WAIT`. `EINTR` is retried.
- File safety: the lock file is opened with `O_NOFOLLOW|O_CLOEXEC` and mode 0600, and must be the user's own regular file. The temp is in the same folder, created with `create_new` at 0600 and fsynced before the rename. A read-only folder fails at `open(O_CREAT)` without waiting. The missing directory fsync after the rename is unchanged from before. Its only effect is that after a power cut the previous complete list may come back; the file is never torn. This is out of scope for a cross-window lock.
- Product choice: skipping after 2 s is acceptable. The lock is held only for one small read and one write, so a 2 s wait means the holder is stuck. A failed forget shows `recent_failed` to the user. A failed record is logged at debug level, and the entry stays in that window's memory until the next successful record reloads the file. Losing one convenience entry while another holder is stuck is better than freezing the UI thread. A retry queue is not needed.
- Timing under load: the 100 ms `is_finished` check can only pass vacuously in the safe direction. In `rlock_a_change_reads_the_list_only_once_it_holds_the_lock`, the main thread has about 1.9 s to write and release, and `/tmp` is tmpfs here, so fsync costs nothing. The racing tests retry only `WouldBlock`. I found no realistic flake.
- Compile spots from the notes: `Errno::INTR`/`WOULDBLOCK` patterns, `OFlags::…bits() as i32`, `Uid::is_root`, `pub(super)` visibility, scope/`catch_unwind` captures and the test imports (`Duration`, `Instant`, `symlink`, `MetadataExt`, `t`) all match patterns already in the crate.

## Files read
- crates/vr-ide/src/ssh/recent.rs: diff + `load`, `to_record`, `from_record`
- crates/vr-ide/src/ssh/remote_recent.rs: diff
- crates/vr-ide/src/ssh/tests.rs: diff + imports and helpers at the top
- crates/vr-ide/src/remote_connect_tests.rs: diff
- crates/vr-ide/src/commands/ssh.rs:625-668 (`record`, `forget_target`)
- crates/vr-ide/src/remote/mod.rs:110-158 (`load_recent`, `record_recent`, `forget_recent`)
- crates/vr-ide/src/recovery.rs:380-394 (`create_private_dir`, `create_private_file`)
- crates/vr-ide/tests/remote_guard.rs:60-110, 236-300, 548-625, 1475-1505 (state-folder guard)
- crates/vr-ide/src/session_tests.rs:225-240, legacy/tests.rs:120-135 (other state-folder listings: not affected)

## Rule check FU-RLOCK
| Rule | Status | Evidence |
|---|---|---|
| LIFE | pass | flock on the open fd: released on drop, panic and process death; wait bounded by `LOCK_WAIT`; `rlock_the_lock_is_let_go_on_return_on_error_and_on_panic`, `rlock_a_stuck_holder_…` |
| Concurrency (RMW under lock, re-read, no deadlock) | pass | `load` inside `with_lock` in all four change paths; one lock per call; `rlock_a_change_reads_the_list_only_once_it_holds_the_lock` |
| File safety | pass | NOFOLLOW/CLOEXEC/0600 + owner/regular-file check; temp in the same folder with create_new, fsync, rename; read-only folder fails fast (test) |
| Product choice (skip after 2 s) | pass | acceptable: forget surfaces a warning, record logs it; a holder only exceeds 2 s when stuck |
| USER-13 | pass | code decides locking, waiting, giving up and the no-op forget; nothing is left to the user or the model |
| USER-21 | pass | test data uses example.com, bob@gone.example.com, /srv/project-a, web1/web2 |
| BASE-2 (callers/contracts) | fail | `remote_guard.rs` `OWN_STATE` not updated for the new lock file (finding above) |

CHANGES_REQUESTED

---

# Re-review FU-RLOCK — fix round 1 (commit f4abf9a, diff only)

## Earlier finding
- [major] `remote_guard.rs` `OWN_STATE` is missing `remote-recent.lock`: **fixed**. The entry is added next to `remote-recent`, and its comment says the temp file is renamed away before any snapshot. The check is an exact match on the first name (`top == *n`), so `remote-recent.lock` now passes and every other new name is still reported. The fix opens no new problem.

## Developer's claim: `ssh-recent.lock` cannot appear in a guarded folder
**Conclusion confirmed; the reason given is wrong.** The guard does run `/ssh` and `/remote forget`: `sweep_slash` and `sweep_slash_mixed` (remote_guard.rs:1974, :2102) type every `SLASH_COMMANDS` entry, including `ssh` (`ArgKind::Ssh`) and `remote forget` (`ArgKind::RemoteForget`), with the arguments `""`, `"1"` and a path (`slash_args` `_` arm). Even so, `ssh-recent.lock` is never created:
- `with_lock` on `ssh-recent` is reached only from `recent::record` (via `commands::ssh::record`, which runs only when an ssh tab is marked logged in or exits with 0, commands/ssh.rs:602) or from `recent::remove_target` after the unlocked pre-check found a line for the target.
- Every program the guard can start resolves to the spy, which prints nothing to the terminal and ends with `exit 1` (remote_guard.rs:639). So an ssh tab is never marked logged in and never exits 0, and `record` never runs.
- With no record, `ssh-recent` holds no line for any target. `remove_target` returns from its pre-check without taking the lock, so no lock file is made.
- Consistent with this: `ssh-recent` itself is not in `OWN_STATE`, and the guard already passes with that list. Any path that would create the lock on record would also create `ssh-recent`.

No new findings.

## Files read (re-check)
- `git show f4abf9a` (crates/vr-ide/tests/remote_guard.rs)
- crates/vr-ide/tests/remote_guard.rs:627-660 (the spy), 1965-2015 and 2095-2130 (the slash sweeps)
- crates/vr-ide/src/commands/slash.rs:250-270 (the `ssh` and `remote forget` entries)
- crates/vr-ide/src/commands/ssh.rs:590-620 (when a tab is recorded)

## Rule check FU-RLOCK (re-check)
| Rule | Status | Evidence |
|---|---|---|
| BASE-2 | pass | `OWN_STATE` now lists `remote-recent.lock` (f4abf9a); no other guarded listing gains a name |
| LIFE, Concurrency, File safety, Product choice, USER-13, USER-21 | pass | unchanged from round 1 (f4abf9a touches only the guard list) |
| USER-21 | pass | the new comment names no hosts, projects or accounts |

APPROVED
