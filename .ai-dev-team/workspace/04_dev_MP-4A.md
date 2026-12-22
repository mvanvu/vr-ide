# MP-4A Private copy store for server videos + safe opener of the desktop's player

Status: DONE, fix round 1 applied (see `## Fix round 1`); test run and guard wait for the batch gate (runtime: pending gate).

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, SubagentHandback (Agent not used).

## Files
- `crates/vr-ide/src/media_copy.rs` (new): `Store`, 20 tests.
- `crates/vr-ide/src/media_player.rs` (new): `launch`, `Limiter`, 5 tests.
- `crates/vr-ide/src/links.rs`: `opener`, `find_program`, `opener_command`, `spawn_opener`, `spawn_opener_on`, `Opener`.
- `crates/vr-ide/src/links_tests.rs`: 3 new tests, 2 changed for the new types.
- `.ai-dev-team/capabilities.md`: one entry.
- Added in the finishing run: `crates/vr-ide/src/lib.rs` (2 `pub mod` lines) and `crates/vr-ide/src/place_audit_tests.rs`: `LOCAL_STATE` gets `"media_copy.rs"`, the `links.rs` `local-state` row is 2; media_copy.rs umask test skips with a printed reason when `unshare(CLONE_FS)` is refused.

## API for MP-4B
- `media_copy::Store`: keep one `Arc<Store>` in `App` (`Store::new()` reads the environment and touches no disk; tests: `Store::at(vec![tempdir])`). All calls can wait for the disk: call `sweep` (once at the start), `copy` and `get` on a worker.
- `copy(&At, &Seen, &[u8]) -> Result<LocalPath, CopyError>`: creates or reuses. `get(&At, &Seen) -> Option<LocalPath>`: at a click ask it first; `None` = the copy lost its room or was deleted, so read the file again and `copy`.
- `remove_all()`: call on normal quit, SIGTERM, loop failure and before an IDE reload starts the new process; it closes the store (`CopyError::Closed` afterwards), so call it only when the process really ends. `Drop` does the same. Returns after 1 s at most, whatever the disk does; a second call and the later `Drop` add no wait. It may be called on the UI thread; the process may end right after it, the next start sweeps what is left.
- `media_player::launch(&LocalPath) -> Result<links::Opener, LaunchError>`: a local video through `At::local()`, a server video through the store's path. On `Failed(e)` with `e.kind() == NotFound` for a copy: copy again. `Opener` is a join handle that gives the exit status of `xdg-open`; it may be dropped.
- `media_player::Limiter::allow(Instant::now())` before each launch, one limiter for the window. A refused request also starts the pause anew, so a held Enter in a terminal starts one player. Still ignore `KeyEventKind::Repeat`.
- Tests: under `cfg(test)` `launch` checks the file and records the URL on its own thread: `media_player::take_launched()` must run on the thread that called `launch`.
- `CopyError::Io` and `LaunchError::Failed` hold system texts, which can name a path of this machine: `ui::safe_text::sanitize` before the screen (SEC-MP-15).

## Decisions
- D1 (MP-4A) No opener in an absolute `PATH` folder, or no `PATH`: a link reports the same "No such file or directory (os error 2)" as a failed start; no built-in default folders.
- D2 (MP-4A) "Oldest" = least recently asked for: a copy handed out just now for a player is not the next one deleted.
- D3 (MP-4A) A refused launch renews the 1 s pause (key repeat arrives as presses in a plain terminal, SEC-MP-9 "nothing launches by key repeat").
- D4 (MP-4A) A path with `..`, or a relative one, is refused (`Failed(InvalidInput)`): `App::resolve` already hands over clean absolute paths, and a program that resolves `..` in a URL ignores links.
- D5 (MP-4A) `spawn_opener` gives the exit status of the opener. Whether MP-4B shows a message for a non-zero status is its choice; without a player installed `xdg-open` starts and then fails, which only this status shows. On some desktops the status is the player's own.
- D6 (MP-4A) `copy` refuses a name that is no video (`NotVideo`) instead of giving it another extension.
- D7 (MP-4A, changed in round 1) The race of a sweep with a folder being created needs no second lock: the sweep never creates a file; it deletes a folder without a lock file only when it is empty (`rmdir`), and one with a lock file only while holding that lock. The creator uses `O_EXCL`, then takes the lock and checks that the file is still linked; whoever loses uses another name.
- D8 (MP-4A) A sweep takes a folder only when its name is `media-` + 16 lower-case hex digits and everything in it is a regular file: an empty `lock` and `video-<n>.<video extension>`. A link in it counts as foreign, so the whole folder stays.
- D9 (MP-4A) The removal at the end goes by the names in the store's own folder: a link planted under a copy name goes (not followed), any other name stays and keeps the folder.
- D10 (MP-4A) When no thread can start at the exit, nothing is deleted then and the next start sweeps: deleting on the calling thread could hang the exit.

## Limits
- `remove_all` gives the disk 1 s; on a slower or hung one, or at the thread limit, the copies stay (0700 / 0600) until the next start sweeps them.
- A folder of a killed run into which something foreign was put stays for good, its copies too.
- A full disk costs old copies even when their room is not enough for the new one.
- A foreign-owned folder cannot be tested without a second user; `own_folder` compares `st_uid`.
- The umask test gives its thread its own umask with `unshare(CLONE_FS)`; where a seccomp profile refuses `unshare` the test skips with a printed reason.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| private parent folder | session.rs | `session::private_dir` |
| program lookup in absolute PATH folders | vr-git `find_git` (private, reads a prepared environment) | same rules in `links::find_program` |
| opener, reaping, test recorder | links.rs | extended, same recorder pattern |
| regular-file open | vr-core | `vr_core::open_regular` |
| video extension list | vr-media | `vr_media::kind_of` |
| flock leftovers | vr-server fs_write.rs | pattern followed (not a dependency of the app) |
| executable test script, local path in tests | exec_tests.rs, workspace.rs | `write_executable`, `test_local` |

## Failure cases
- Player still holding a deleted copy: test `media_copy.rs::the_oldest_copies_go_first_and_a_reader_keeps_its_file`, and the sweep test.
- Two IDEs running: test `media_copy.rs::sweep_removes_only_own_folders_whose_lock_is_free`.
- Crash between folder and lock creation: same test, the empty folder `media-00000000000000c2`.
- Sweep while another IDE creates its folder: test `media_copy.rs::a_folder_taken_by_a_sweep_is_not_claimed`.
- umask 000: test `media_copy.rs::a_copy_is_private_whatever_the_umask_and_named_by_the_store`.
- Planted links: tests `media_copy.rs::a_link_at_the_parent_folder_moves_to_the_next_base`, `a_taken_media_folder_name_is_not_used`, `a_link_at_the_file_name_is_not_followed`.
- Failure halfway through a write: test `media_copy.rs::a_failed_write_leaves_no_file`.
- Folder deleted by hand while the IDE runs: test `media_copy.rs::a_store_folder_removed_by_hand_is_made_again`.
- A worker still copying after the exit path: test `media_copy.rs::remove_all_empties_and_closes_the_store`.
- Look-alike folder, foreign file in a store folder, full disk, hung disk at the exit, no thread for the opener: tests in `## Fix round 1`.
- Repeated click, held Enter: test `media_player.rs::the_limiter_lets_one_launch_through_per_pause`.
- Not a video, folder, FIFO, device, short file, missing file: test `media_player.rs::only_a_real_video_is_handed_on`.
- No opener, broken opener: test `media_player.rs::a_missing_or_broken_opener_is_told_apart`.
- Tests touching the real runtime folder or a real player: `Store::at` takes the base folders; `launch` and `links::opener` have no process start under `cfg(test)`.
- Screen states, sign-out, network: n-a, no screen and no network in this task.

## Tests for the gate
Red proof is reasoned (batch mode, no test run): what makes each test fail.
| Test | Proves | Fails when |
|---|---|---|
| media_copy `a_copy_is_private_whatever_the_umask_and_named_by_the_store` | SEC-MP-11 modes, names | a file or folder is created with the default mode, or the server's name is used |
| `one_copy_per_place_path_and_version` | SEC-MP-12 reuse | the key misses the place, path or version; a cut copy is handed out |
| `the_oldest_copies_go_first_and_a_reader_keeps_its_file` | SEC-MP-12 bound | no eviction, wrong order, or eviction before the size check |
| `a_failed_write_leaves_no_file` | SEC-MP-11 | the unlink after a failed write is missing |
| `a_link_at_the_file_name_is_not_followed` | SEC-MP-11 | `O_EXCL` / `O_NOFOLLOW` or the no-follow stat is missing |
| `a_link_at_the_parent_folder_moves_to_the_next_base` | SEC-MP-11 fallback | `private_dir` is not called or the first error ends the search |
| `a_taken_media_folder_name_is_not_used` | SEC-MP-11 | an existing name is accepted |
| `a_folder_taken_by_a_sweep_is_not_claimed` | SEC-MP-12 | the link count check or the lock is missing |
| `sweep_removes_only_own_folders_whose_lock_is_free` | SEC-MP-12, AC-10 | the sweep ignores the lock, follows a link, needs a lock file in an empty folder, or skips the second base |
| round 1: `a_sweep_leaves_a_folder_that_no_store_made_as_it_is`, `a_foreign_file_in_the_stores_own_folder_stays`, `a_full_disk_costs_the_oldest_copies_before_the_new_one_fails`, `another_write_error_costs_no_copy`, `leaving_does_not_wait_for_a_disk_that_hangs`, `a_removal_that_had_to_wait_still_takes_a_late_copy`; links_tests `no_opener_starts_without_a_thread_to_reap_it` | SEC-MP-10, SEC-MP-12, AC-10 | see `## Fix round 1` |
| `remove_all_empties_and_closes_the_store`, `dropping_the_store_removes_its_folder` | AC-10 | the folder stays, or a late copy makes a new one |
| `a_store_folder_removed_by_hand_is_made_again` | recovery | the `NotFound` arm is missing |
| `a_name_without_a_video_extension_makes_nothing`, `the_bases_are_the_runtime_then_the_cache_folder` | SEC-MP-11 | any extension is accepted; a relative base is used |
| media_player `only_a_real_video_is_handed_on` | SEC-MP-1, SEC-MP-9 | the content check is missing or a FIFO is opened (the test would hang) |
| `the_url_escapes_every_byte_that_is_not_plain`, `the_opener_gets_one_url_of_the_checked_file` | SEC-MP-10 | lossy text, a missing escape, a shell |
| `a_missing_or_broken_opener_is_told_apart` | AC-6 typed result | the errors are merged |
| `the_limiter_lets_one_launch_through_per_pause` | SEC-MP-9 pause | no pause, or a refused request does not renew it |
| links_tests `the_opener_runs_apart_from_the_window` | SEC-MP-10 | no `current_dir`, process group or null stream; target passed as text |
| `the_opener_is_looked_up_in_absolute_path_folders_only` | SEC-MP-10 | relative or empty `PATH` entries count |
| changed: `the_opener_gets_the_url_as_its_one_argument_without_a_shell`, `opener_gets_the_argument_without_browser` | URL opening as before | argument, `BROWSER` |
Guards to run with them: `place_audit` (lib), `ssh_sources`, `remote_guard`.

## Self-review
- Read the diff against SEC-MP-9..12 line by line: magic list, allowed URL bytes, modes, flags, lock, bases match the text.
- Every place that opens, creates or deletes in the store goes through an open folder descriptor with no-follow; no path of the server reaches a file name (only the extension of the fixed list).
- Only links.rs uses the opener (`grep spawn_opener OPENER`): both callers changed; `ssh_sources` still finds one `Command::new(program)` in links.rs.
- Round 1: every `unlinkat` read again: each deletes a recorded copy, a copy name, the lock file or an empty folder; no `CREATE` in the sweep; the only wait of the exit path is `recv_timeout`; every started child goes to a thread that already runs.


## Commands
- 12:30-12:34: warm copy of `qa-artifacts/MP-3/target-dev`; `run-heavy.sh cargo check --manifest-path Cargo.toml -p vr-ide --all-targets` (CARGO_TARGET_DIR `qa-artifacts/MP-4A/target-dev`) → exit 0, `Finished \`dev\` profile [unoptimized] target(s) in 11.57s`, 0 lines starting `warning` or `error` (`qa-artifacts/MP-4A/check.log`). The command queued behind two builds of the shared heavy slots.
- `rustfmt --edition 2024 --check` on media_copy.rs, media_player.rs, links.rs, links_tests.rs, place_audit_tests.rs → clean.
- Progress: 12:30 read notes; 12:31 lib.rs, audit rows, umask test; 12:34 check passed. One wrong `perl` pattern prepended a block to media_copy.rs; removed at once and the change made with Edit (the passed check covers the final file).

## Fix round 1
12:39 review read, 12:42-12:43 code and tests, 12:48 check passed. Files: `crates/vr-ide/src/media_copy.rs`, `links.rs`, `links_tests.rs` (`media_player.rs` unchanged). Tests were not run (batch mode); the reason each one fails is by reading.

1. [major] sweep deletes foreign files: **fixed**. `sweep` takes only `media-` + 16 lower-case hex digits; `sweep_one` creates nothing, takes the lock of an existing lock file, and deletes only when every entry is a regular file that is the empty `lock` or `video-<n>.<video extension>`; an unreadable list counts as foreign. A folder without a lock file goes only by `rmdir`, so only when empty. `remove` deletes copy names only, the lock file last, so a removal cut halfway is still recognised. Stricter than the review: a planted link keeps the whole folder in a sweep (brief: "any foreign entry stays byte-identical"), and the store's own exit also leaves a foreign file.
   - `a_sweep_leaves_a_folder_that_no_store_made_as_it_is` (18 look-alikes; paths, change times and contents compared): fails when the name or an entry check is missing, or a lock file is made.
   - `sweep_removes_only_own_folders_whose_lock_is_free` (hex names): fails when a real leftover stays (crashed, killed before the lock file, killed after the copies went).
   - `a_foreign_file_in_the_stores_own_folder_stays`: fails when `remove` deletes every entry.
2. [major] opener without a waiting thread: **fixed**. `spawn_opener_on` starts the thread first and hands it the child; no thread = nothing started and an error, a failed start = the thread ends with its channel.
   - links_tests `no_opener_starts_without_a_thread_to_reap_it`: a stack of 2^62 bytes makes the thread start fail; the program does not exist, so the old order answers `NotFound` and fails the test. No child, no timing.
3. [minor] full folder: **fixed**. On `StorageFull` / `QuotaExceeded` `add` deletes the oldest copy and writes again until none is left, then returns the error.
   - `a_full_disk_costs_the_oldest_copies_before_the_new_one_fails`: fails without the retry, with the wrong order, or when a third copy goes needlessly.
   - `another_write_error_costs_no_copy`: fails when every error frees copies.
4. [minor] exit without a limit: **fixed** in the store. `remove_all` closes the store through an atomic flag, removes on a thread `vr-media-end` and waits 1 s at most (`EXIT_WAIT`, as `DROP_WAIT` in session.rs); later calls and `Drop` return at once.
   - `leaving_does_not_wait_for_a_disk_that_hangs`: the folder's lock is held by the test; any wait without a limit, also a second one, hangs it.
   - `a_removal_that_had_to_wait_still_takes_a_late_copy`: fails when the thread does not empty the folder after the worker's copy, or the store stays open.
   - The other tests wait for the removal without a limit (`store()` helper), so a slow machine fails none.
5. [minor] lock test: **fixed**. `a_folder_taken_by_a_sweep_is_not_claimed` unlocks explicitly; it also covers the empty folder taken before the lock file is made.

### New states (round 1)
The removal thread:
- quit: the process may end while it runs; what is left is swept at the next start (lock file last).
- second request, `Drop` after it: returns at once; test `leaving_does_not_wait_for_a_disk_that_hangs`.
- concurrent writer: the thread waits for the worker and takes its copy too; test `a_removal_that_had_to_wait_still_takes_a_late_copy`.
- a call that never returns: the caller goes on after 1 s; same first test.
- an error halfway: a copy that cannot be deleted keeps the lock file, so the next sweep tries again.
- no thread to be had: D10. Cancel, input change: n-a, the end is final.

### Check (after the last edit)
`run-heavy.sh cargo check --manifest-path /home/vu-dev/DEV/vr-ide/Cargo.toml -p vr-ide --all-targets`, `qa-artifacts/MP-4A/check-r1.log`:
```
    Checking vr-ide v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 12.36s
exit 0   (0 lines starting with warning or error)
```
`rustfmt --edition 2024 --check` on the three files: clean.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | round 1: only the five findings; `git diff` of the round touches `media_copy.rs`, `links.rs`, `links_tests.rs` (the `lib.rs` line in the tree is another task's) |
| BASE-2 | pass | `## API for MP-4B`: signatures unchanged in round 1; `qa-artifacts/MP-4A/check-r1.log` |
| BASE-3 | pass | `## Fix round 1`: a test per finding with what fails it; batch mode, no run |
| BASE-4 | pass | `## Fix round 1`, Check; `qa-artifacts/MP-4A/check-r1.log` exit 0 |
| BASE-5 | pass | the only cargo command of the round went through `run-heavy.sh` |
| BASE-6 | pass | `rule-checks.sh comments MP-4A`: all lines of this task's files read, all `other`; round 1 comments state traps or contracts |
| BASE-7 | pass | no commit made |
| BASE-9 | pass | `media_copy.rs:405` every entry checked before a sweep deletes; `:109` size and extension; `media_player.rs:59` checked_url |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | the queued check ran as a background task, resumed by its notification, no wait loop |
| BASE-15 | pass | no task or process stopped |
| BASE-16 | pass | `## Reuse`; bounded wait after the pattern of `DROP_WAIT` in session.rs |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | these notes, `Progress` line under `## Commands` |
| BASE-24 | pass | no index or history command; `git status --short` shows changes unstaged |
| BASE-27 | pass | `media_copy.rs` tests use temp folders only; the new opener test starts no program |
| BASE-32 | pass | D-MP-2 and D1..D6 kept; D7 changed by finding 1 and recorded; D8..D10 added |
| BASE-38 | pass | rustfmt run on the three files of the round only |
| BASE-54 | pass | build output, logs and copies only in `qa-artifacts/MP-4A/`; nothing removed |
| BASE-56 | pass | round 1 adds no option; `spawn_opener_on` and `exit_wait` exist so the failure cases can be tested |
| COST-1 | pass | one `run-heavy.sh cargo check` in round 1 |
| COST-2 | pass | check only, no test, build or clippy |
| COST-3 | pass | no sleep or polling loop; ended the turn while the check queued |
| COST-5 | pass | the one background task of the round ended; nothing left running |
| COST-8 | pass | batched reads; edits by Edit and `perl -pi` |
| COST-16 | pass | output in `qa-artifacts/MP-4A/check-r1.log`, only its end read |
| COST-31 | pass | `## Failure cases`, `### New states (round 1)`, `## Self-review` |
| COST-37 | pass | `RUSTC_WRAPPER=sccache`, warm target folder |
| COST-38 | pass | one check after the last edit; tests listed in `## Fix round 1` and `## Tests for the gate` |
| COST-39 | pass | the new opener test starts no child; the others join theirs (`links_tests.rs`, `media_player.rs`) |
| AC-6 | pass | opener only: `media_player.rs:59-96` check and URL, `links.rs:773` spawn; compiled, runtime: pending gate |
| AC-10 | pass | copy store only: `media_copy.rs:109` copy, `:145` remove_all, `:172` sweep; compiled, runtime: pending gate |
| SEC-1 | pass | `media_player.rs:59`: one `vr_core::open_regular`, 12 bytes read; test `only_a_real_video_is_handed_on` (pending gate) |
| SEC-9 | pass | `media_player.rs:77` magic list, `:121` pause; read against the threat model 12:32 |
| SEC-10 | pass | `links.rs` `spawn_opener_on`: waiting thread before the child, cwd `/`, null stdio, process group; `media_player.rs:87` URL bytes |
| SEC-11 | pass | `media_copy.rs:208` private_dir, `:371` O_EXCL O_NOFOLLOW 0600, `:377` own folder without links |
| SEC-12 | pass | `media_copy.rs:29` 256 MiB, `:284` oldest first, `:145` removal within 1 s, `:387`-`:425` sweep of the store's own names and files only |
| SEC-15 | pass | this task prints nothing to the screen; `CopyError::Io` / `LaunchError::Failed` texts are noted for MP-4B to sanitize (`## API for MP-4B`) |

n-a: BASE-8 (no new dependency, no Cargo.toml change) · BASE-10 (merged into COST-26) · BASE-12, BASE-13 (nothing written outside the repo, nothing untracked deleted) · BASE-17, BASE-22 (no toolchain change, no new config or key names) · BASE-20 (nothing removed) · BASE-21 (no secrets) · BASE-23 (no new way to reach the feature; MP-4B wires the screen)
n-a: BASE-25 (batch mode: the brief forbids clippy here, the guard runs at the gate) · BASE-26, BASE-28, BASE-36, BASE-39 (no rewrite, third-party code, app scope or schema)
n-a: BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-41, BASE-43 (no browser, shared app data, container, other environment, outward write, credential or access rule)
n-a: BASE-34 (no step was refused) · BASE-35, BASE-45, BASE-52 (leader records, no new criterion) · BASE-37, BASE-47, BASE-48 (no runtime defect, computed value or machine state reported) · BASE-42, BASE-44, BASE-53, BASE-55 (no test settings, fakes, stored server value or screen)
n-a: BASE-46 (no runtime evidence claimed, left to the gate) · BASE-49 (no program probed) · BASE-50 (developer, not verifier) · BASE-51 (no temporary experiment)
n-a: COST-4, COST-9 (merged) · COST-6, COST-7, COST-13 (no audit, page read or throwaway script) · COST-10, COST-11, COST-15, COST-18, COST-26, COST-28 (no test or e2e run in batch mode, no goldens)
n-a: COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules) · COST-17, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-30 (no images, sweep, re-check, long run, load or review)

DONE MP-4A
