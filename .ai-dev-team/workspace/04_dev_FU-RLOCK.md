# FU-RLOCK Recent lists get a cross-window lock

Worktree: /home/vu-dev/DEV/vr-ide/.worktrees/fu-rlock (branch team/fu-rlock @52f4521). Build mode: batch (project rule: no cargo per task). Nothing compiled or run by me; every test below is for the batch gate.

## Progress
- Read recent.rs, remote_recent.rs, callers (commands/ssh.rs `record`/`forget_target`, remote/mod.rs `record_recent`/`forget_recent`, remote/forget.rs lines 199-200 and 654-655), existing lock code (vr_config `RecentFiles::update`, `session::take_lock`, `cleanup/lock.rs`, `cleanup/fsx.rs::lock_list`).
- Plan: sibling lock file `<list>.lock` (0600, O_NOFOLLOW|O_CLOEXEC, own regular file), non-blocking flock polled up to LOCK_WAIT (2 s), load + change + store under it; fixed temp name under the lock.
- Built the lock in recent.rs, moved remote_recent's writer onto it, updated two directory-listing assertions, added 8 tests. rustfmt on the 4 changed files.
- capabilities.md line added (main tree).

## What was built
- `crates/vr-ide/src/ssh/recent.rs`
  - `with_lock(path, wait, f)` (pub(super)): makes the 0700 folder, opens `<list>.lock` (create, no truncate, 0600, `O_NOFOLLOW | O_CLOEXEC`), refuses it when it is not the user's own regular file, takes `flock(LOCK_EX | LOCK_NB)` with retries (1 ms doubling to 8 ms) until `wait` ends → `io::ErrorKind::WouldBlock` "another window is changing the recent list" and `f` is not run; `EINTR` retried. The lock is the open file: closed on return, on unwinding of a panic in `f`, by the kernel when the process dies; close-on-exec so a child does not keep it.
  - `LOCK_WAIT` = 2 s (a holder only reads and writes one small file; longer means stuck, and the window fails the change instead of freezing).
  - `lock_path(path)` → `<list>.lock` beside the list (the list itself is replaced by rename on every change, so it cannot carry the lock).
  - `write_records(path, records)`: the old `store` body, shared by both lists: temp in the same folder (the rename never crosses file systems), fsync, rename. Under the lock it is the only writer, so the temp name is fixed `.<name>.tmp` (was `.<name>.<pid>.tmp`): a temp left by a crash is removed by the next writer instead of piling up per pid.
  - `record`: entry check first (an unrecordable entry returns the plain `load`, no lock), then load → change → store inside `with_lock`.
  - `remove_target`: an unlocked `load` first; nothing of the target → returned as is, no lock, no lock file (a line written after that read is ordered after the forget). Otherwise load again under the lock, filter, store.
- `crates/vr-ide/src/ssh/remote_recent.rs`: same `record` / `remove_target` shape on `super::recent::{with_lock, write_records, LOCK_WAIT}`; its own `remote-recent.lock`; its duplicated writer body removed.
- Signatures of `record`, `remove_target`, `load` unchanged (`std::io::Result` = `io::Result`), so no caller changed: commands/ssh.rs, remote/mod.rs, remote/forget.rs untouched.
- Each change takes one list's lock and never the other's: forget runs `forget_recent` then `forget_target` one after the other (remote/forget.rs 199-200, 654-655), so no two locks are ever held at once (no lock order needed).

## Files changed (repo-relative)
- crates/vr-ide/src/ssh/recent.rs
- crates/vr-ide/src/ssh/remote_recent.rs
- crates/vr-ide/src/ssh/tests.rs (8 tests + 4 helpers; one assertion of `sec_s10_sec_5_recent_file_is_private_bounded_and_most_recent_first` now expects the lock file and its 0600 mode)
- crates/vr-ide/tests/remote_guard.rs (round 1: `OWN_STATE` += `remote-recent.lock`)
- crates/vr-ide/src/remote_connect_tests.rs (forced by the storage change: `remote_connect_recent_list_is_private_and_kept_apart_from_local_recents` lines 930-944 now sort the folder listing and expect `remote-recent` + `remote-recent.lock`)
- FT-FORGET command/dialog files: none changed.

## Tests for the gate (all in crates/vr-ide/src/ssh/tests.rs)
| Test | Proves |
|---|---|
| `rlock_two_windows_recording_at_once_both_keep_their_ssh_lines` | two writers (own opens of the lock file, so they contend as two processes do) record 10 lines each at once: all 20 kept; no temp left; lock free afterwards |
| `rlock_two_windows_recording_at_once_both_keep_their_remote_workspaces` | same for `remote-recent` |
| `rlock_forget_under_contention_removes_only_its_target` | a forget of `bob@gone.example.com` (both lists, in sequence) while another writer records 8 other hosts on both: only the target's lines/workspaces go (incl. `-p 22 …`, `ssh://…`), every other one stays |
| `rlock_a_change_reads_the_list_only_once_it_holds_the_lock` | deterministic lost-update check: the test holds the lock, a `record` waits (not finished after 100 ms), the "other window" writes its entry, releases; the result is `[mine, theirs]` (a read before locking would drop `theirs`); stale `.ssh-recent.tmp` gone; same for `remote_recent` |
| `rlock_a_stuck_holder_fails_the_change_in_time_and_nothing_is_written` | held lock: `with_lock(.., 50 ms)` → `WouldBlock`, closure not run, < 1 s; public `record` fails within `LOCK_WAIT` + 1 s, file unchanged; after release it records |
| `rlock_the_lock_is_let_go_on_return_on_error_and_on_panic` | lock free after Ok, after an Err from `f`, after a panic in `f` (catch_unwind) |
| `rlock_a_read_only_folder_fails_the_change_at_once` | 0500 folder (skipped as root): both lists' `record` → Err in < 1 s, file unchanged, no lock file made |
| `rlock_a_lock_file_that_is_a_link_or_not_a_file_is_refused` | link at `ssh-recent.lock` → Err, link target untouched, no list written; a directory at `remote-recent.lock` → Err |

Existing tests that cover the unchanged behaviour (must stay green): `ssh::tests::{sec_s10_sec_5_recent_file_is_private_bounded_and_most_recent_first, sec_s10_sec_5_loading_revalidates_every_line_and_migrates_old_targets, sec_5_a_file_others_can_write_is_ignored, sec_s10_a_symlink_at_the_path_is_replaced_not_followed}`, `remote_connect_tests::remote_connect_recent_list_*`, `remote_forget_tests::*` (incl. `forget_recent_entries_match_the_target_however_written`: a missing list stays missing — the no-op forget takes no lock).

Gate commands (from the worktree):
- `cargo test -p vr-ide --lib ssh::tests::rlock_`
- `cargo test -p vr-ide --lib ssh::tests:: remote_connect_tests:: remote_forget_tests:: completion_tests::`
- guard: `cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings`
- round 1: `cargo test -p vr-ide --test remote_guard`

## Spots only the gate can confirm (not compiled)
- `pub(super)` items of `ssh::recent` (`with_lock`, `lock_path`, `write_records`, `LOCK_WAIT`) used from `ssh::remote_recent` and `ssh::tests` (both descendants of `ssh`, so visible).
- `match rustix::fs::flock(..) { Err(Errno::INTR) .. Err(Errno::WOULDBLOCK) .. }` (same pattern as cleanup/lock.rs and vr-server/token.rs).
- remote_recent.rs: `of_target` closure used outside and inside the `with_lock` closure (captures only `&Target`, so `Copy`).
- tests: `std::thread::scope` closures that move `held` (drop inside the scope), `catch_unwind` over `&PathBuf` (UnwindSafe), `rustix::process::geteuid().is_root()`.
- `cargo clippy -D warnings` on the new code.

## Red → green (BASE-3, BASE-51)
Not run: project rule forbids cargo per task. Expected red on the parent commit: the race tests (no lock: lost entries, and the same-process pid temp name collides → `create_new` EEXIST → panics in `until_not_busy`), `..reads_the_list_only_once_it_holds_the_lock` (record does not wait: `is_finished` assert fails), stuck-holder/lock/link/read-only tests (no `with_lock` / no lock file). Green at the batch gate.

## Commands run + result
- `rustfmt --edition 2024` on the 4 changed files: exit 0; `git diff -U0` shows only my hunks.
- No cargo (project rule).

## Fix round 1 (review_FU-RLOCK.md, on commit 2408b69)
- [major] remote_guard `OWN_STATE` misses `remote-recent.lock` → fixed: `crates/vr-ide/tests/remote_guard.rs` `OWN_STATE` gets `"remote-recent.lock"` beside `"remote-recent"`, with a comment naming ssh/remote_recent.rs and the lock of ssh/recent.rs `with_lock` (the temp `.remote-recent.tmp` is renamed away inside the change, before any snapshot, so it needs no entry).
- `ssh-recent.lock` in a guarded folder: checked, cannot appear. `ssh-recent` is written only by `commands::ssh::record` (called from the `/ssh` command, commands/ssh.rs:618) and `forget_target` (`/remote forget`); remote_guard.rs drives neither (no `/ssh`, no forget in the file), and `ssh-recent` itself is not in `OWN_STATE`, so such a write would already be reported today. No entry added.
- Commands: `rustfmt --edition 2024 --check crates/vr-ide/tests/remote_guard.rs` → ok. No cargo (project rule).
- Gate command added: `cargo test -p vr-ide --test remote_guard` (Home-layout tests `Machine::new(Layout::Home)` at :2578, :2631, :3761, :3920, :3994, :4054 must stay green).
- Files changed this round: crates/vr-ide/tests/remote_guard.rs.

## Deviations from the plan
- Lock wait is bounded (2 s, then the change fails) instead of a blocking `flock`: a blocking lock on the UI thread would freeze a window behind a stopped holder.
- Temp file name fixed (`.<name>.tmp`) instead of per pid, safe only because the lock makes one writer.

## Out-of-scope issues noticed
- None.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| cross-process lock on a list file | capabilities.md (`flock`, `.lock`), `grep -rn "flock\|File::lock\|lock_exclusive"` | patterns in vr_config `RecentFiles::update` (sidecar `.lock`), `session::take_lock`, `cleanup/lock.rs`, `cleanup/fsx.rs::lock_list` — all private to their modules and fixed to their own files; built one `with_lock` in ssh/recent.rs on the same pattern (sidecar file, NOFOLLOW/CLOEXEC, own-file check as session) and used it for both recent lists |
| private atomic write | recent.rs / remote_recent.rs `store` (duplicated) | merged into `recent::write_records`, used by both |
| private dir / file | `recovery::{create_private_dir, create_private_file}` | reused |

## Failure cases
- Another writer between the read and the write (lost update): test `ssh/tests.rs::rlock_a_change_reads_the_list_only_once_it_holds_the_lock`, `::rlock_two_windows_recording_at_once_both_keep_their_ssh_lines`, `::rlock_two_windows_recording_at_once_both_keep_their_remote_workspaces`
- Forget under contention removes only its target: test `ssh/tests.rs::rlock_forget_under_contention_removes_only_its_target`
- Lock held across a slow call or a dialog: n-a: the locked closure only runs `load` and `store` of that one list; the callers (`commands::ssh::record/forget_target`, `RemoteUi::record_recent/forget_recent`) call after the dialog answer, with nothing else inside; a stuck holder is bounded by test `::rlock_a_stuck_holder_fails_the_change_in_time_and_nothing_is_written`
- Lock file in a read-only dir: test `ssh/tests.rs::rlock_a_read_only_folder_fails_the_change_at_once`
- Rename across filesystems: n-a: the temp is created in the list's own folder (`write_records`), so the rename is always within one file system; a link at the list path is replaced, not followed (existing test `sec_s10_a_symlink_at_the_path_is_replaced_not_followed`)
- Deadlock when one path locks both lists: n-a: each list has its own lock file and no code path holds two (`with_lock` doc; forget calls the two lists in sequence, remote/forget.rs 199-200 and 654-655); the sequence under contention runs in `::rlock_forget_under_contention_removes_only_its_target`
- Crash halfway (temp + rename): existing atomic write kept; a stale temp is removed by the next writer: test `::rlock_a_change_reads_the_list_only_once_it_holds_the_lock` (stale `.ssh-recent.tmp` gone)
- Lock released on panic / error / return (LIFE): test `ssh/tests.rs::rlock_the_lock_is_let_go_on_return_on_error_and_on_panic`; on process death: n-a for a test: the lock is the open file description, which the kernel closes with the process (same mechanism as the close the panic test checks)
- A planted link or non-file at the lock path: test `ssh/tests.rs::rlock_a_lock_file_that_is_a_link_or_not_a_file_is_refused`

## Self-review
- Read under lock: both `record` and `remove_target` call `load` inside the `with_lock` closure; the only unlocked reads are the plain display `load`s and the no-op forget pre-check (no write follows them).
- Polling fairness: a tight loop of writers can keep a poller out; real windows never loop, and the tests that loop retry `WouldBlock` (`until_not_busy`) so a slow disk cannot flake them while any other error still fails.
- UI-thread cost: an uncontended change adds one open + one flock; contended worst case 2 s then an error the callers already handle (debug log / `false`).
- Old vr-ide builds without the lock still write with their pid temp name: no clash with `.<name>.tmp`.
- The stuck-holder test spends `LOCK_WAIT` (2 s) on purpose to cover the public path.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff limited to the two storage files, their tests, one forced assertion in remote_connect_tests.rs and (round 1) one `OWN_STATE` entry in tests/remote_guard.rs |
| BASE-2 | pass | public signatures unchanged; no caller edited; round 1: remote_guard `OWN_STATE` lists the new `remote-recent.lock`, `ssh-recent.lock` checked (no guarded path writes it) |
| BASE-3 | pass | tests written with the code; red/green left to the batch gate (project rule), expected reds listed |
| BASE-6 | pass | comments English, say why; no bug history |
| BASE-11 | pass | no checkout/restore/stash/switch |
| BASE-16 | pass | Reuse table; capabilities.md line added |
| BASE-19 | pass | notes created before the first change, progress lines |
| BASE-24 | pass | nothing staged or committed |
| BASE-38 | pass | rustfmt only on the 4 changed files, only my hunks in the diff |
| BASE-51 | n-a | no cargo per task (project rule); the gate run on the parent commit is the red |
| BASE-54 | pass | no scratch output written outside qa-artifacts/FU-RLOCK |
| COST-8 | pass | batched reads and edits |
| COST-31 | pass | Failure cases and Self-review above |
| COST-5 | pass | nothing started, nothing left running |
| USER-13 "vr-ide code is the primary decision maker" | pass | code decides locking, waiting, giving up after `LOCK_WAIT`, and skipping the lock for a no-op forget; nothing asked of the user or model |
| USER-21 "never name the user's other projects, customers, hosts, key files, accounts or company" | pass | test data: example.com hosts, bob@gone.example.com, /srv/project-a, /w, web1, web2 |

LIFE (pack line from the brief, no rule ID given) "a lock is always released (drop, panic, process exit); a stale lock of a dead process never blocks forever": pass — lock = open file closed on return/panic/exit (kernel), CLOEXEC; bounded wait; tests `rlock_the_lock_is_let_go_on_return_on_error_and_on_panic`, `rlock_a_stuck_holder_fails_the_change_in_time_and_nothing_is_written`
