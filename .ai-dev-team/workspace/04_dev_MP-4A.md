# MP-4A Private copy store for server videos + safe opener of the desktop's player

Status: DONE. Code and tests written, `mod` lines added, one `cargo check` passed with no warning (12:35); test run and guard wait for the batch gate (runtime: pending gate).

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, SubagentHandback (Agent not used).

## Files
- `crates/vr-ide/src/media_copy.rs` (new): `Store`, 13 tests.
- `crates/vr-ide/src/media_player.rs` (new): `launch`, `Limiter`, 5 tests.
- `crates/vr-ide/src/links.rs`: `opener`, `find_program`, `opener_command`, `spawn_opener`, `Opener`.
- `crates/vr-ide/src/links_tests.rs`: 2 new tests, 2 changed for the new types.
- `.ai-dev-team/capabilities.md`: one entry.
- Added in the finishing run: `crates/vr-ide/src/lib.rs` (2 `pub mod` lines) and `crates/vr-ide/src/place_audit_tests.rs`: `LOCAL_STATE` gets `"media_copy.rs"`, the `links.rs` `local-state` row is 2; media_copy.rs umask test skips with a printed reason when `unshare(CLONE_FS)` is refused.

## API for MP-4B
- `media_copy::Store`: keep one `Arc<Store>` in `App` (`Store::new()` reads the environment and touches no disk; tests: `Store::at(vec![tempdir])`). All calls can wait for the disk: call `sweep` (once at the start), `copy` and `get` on a worker.
- `copy(&At, &Seen, &[u8]) -> Result<LocalPath, CopyError>`: creates or reuses. `get(&At, &Seen) -> Option<LocalPath>`: at a click ask it first; `None` = the copy lost its room or was deleted, so read the file again and `copy`.
- `remove_all()`: call on normal quit, SIGTERM, loop failure and before an IDE reload starts the new process; it closes the store (`CopyError::Closed` afterwards), so call it only when the process really ends. `Drop` does the same.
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
- D7 (MP-4A) The race of a sweep with a folder being created needs no second lock: the sweep creates a missing lock file and takes it, the creator uses `O_EXCL`, then takes the lock and checks that the file is still linked; whoever loses uses another name.

## Limits
- `remove_all` waits for a copy being written (at most 16 MiB) and for the disk that holds the folder; a hung network home as cache folder would hold the exit.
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
- Crash between folder and lock creation: same test, folder `media-nolock`.
- Sweep while another IDE creates its folder: test `media_copy.rs::a_folder_taken_by_a_sweep_is_not_claimed`.
- umask 000: test `media_copy.rs::a_copy_is_private_whatever_the_umask_and_named_by_the_store`.
- Planted links: tests `media_copy.rs::a_link_at_the_parent_folder_moves_to_the_next_base`, `a_taken_media_folder_name_is_not_used`, `a_link_at_the_file_name_is_not_followed`.
- Failure halfway through a write: test `media_copy.rs::a_failed_write_leaves_no_file`.
- Folder deleted by hand while the IDE runs: test `media_copy.rs::a_store_folder_removed_by_hand_is_made_again`.
- A worker still copying after the exit path: test `media_copy.rs::remove_all_empties_and_closes_the_store`.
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
| `sweep_removes_only_own_folders_whose_lock_is_free` | SEC-MP-12, AC-10 | the sweep ignores the lock, follows a link, needs a lock file, or skips the second base |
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


## Commands
- 12:30-12:34: warm copy of `qa-artifacts/MP-3/target-dev`; `run-heavy.sh cargo check --manifest-path Cargo.toml -p vr-ide --all-targets` (CARGO_TARGET_DIR `qa-artifacts/MP-4A/target-dev`) → exit 0, `Finished \`dev\` profile [unoptimized] target(s) in 11.57s`, 0 lines starting `warning` or `error` (`qa-artifacts/MP-4A/check.log`). The command queued behind two builds of the shared heavy slots.
- `rustfmt --edition 2024 --check` on media_copy.rs, media_player.rs, links.rs, links_tests.rs, place_audit_tests.rs → clean.
- Progress: 12:30 read notes; 12:31 lib.rs, audit rows, umask test; 12:34 check passed. One wrong `perl` pattern prepended a block to media_copy.rs; removed at once and the change made with Edit (the passed check covers the final file).

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: only this task's files (lib.rs: two `pub mod` lines); `02_tasks-media.md` and `04_dev_MP-3T.md` are not mine |
| BASE-2 | pass | API listed under `## API for MP-4B` unchanged by the finishing run; compile in `qa-artifacts/MP-4A/check.log` |
| BASE-3 | pass | batch mode: tests listed with what fails them under `## Tests for the gate` |
| BASE-4 | pass | `## Commands`; `qa-artifacts/MP-4A/check.log` |
| BASE-5 | pass | the only cargo command went through `run-heavy.sh` |
| BASE-6 | pass | `rule-checks.sh comments MP-4A`: only `other` hits, the links.rs / links_tests.rs ones state traps or contracts |
| BASE-7 | pass | no commit made |
| BASE-9 | pass | `media_player.rs:59` checked_url, `media_copy.rs:104` size and extension checks before any disk use |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | the queued check ran as a background task, resumed by its notification, no wait loop |
| BASE-15 | pass | no task or process stopped |
| BASE-16 | pass | `## Reuse`; `.ai-dev-team/capabilities.md:349` |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | these notes, `Progress` line under `## Commands` |
| BASE-24 | pass | no index or history command; `git status --short` shows changes unstaged |
| BASE-27 | pass | `media_copy.rs` tests use `Store::at(tempdir)`; `media_player.rs` launch under test starts no player |
| BASE-32 | pass | D-MP-2 and D1..D7 kept; no playback or ffmpeg packaging in the diff |
| BASE-38 | pass | rustfmt run on the five files named under `## Commands` only |
| BASE-54 | pass | build output only in `qa-artifacts/MP-4A/` |
| BASE-56 | pass | finishing run adds only the two `mod` lines, the audit rows and the test skip |
| COST-1 | pass | one `run-heavy.sh cargo check` |
| COST-2 | pass | check only, no test, build or clippy |
| COST-3 | pass | no sleep or polling loop; ended the turn while the check queued |
| COST-5 | pass | the one background task ended (exit 0); nothing left running |
| COST-8 | pass | batched reads; edits by Edit and `perl -pi`; no script writing files |
| COST-16 | pass | check output in `qa-artifacts/MP-4A/check.log`, only its end read |
| COST-31 | pass | `## Failure cases`, `## Self-review` |
| COST-37 | pass | `RUSTC_WRAPPER=sccache`, warm target folder |
| COST-38 | pass | batch mode: check after the last edit, tests listed for the gate |
| COST-39 | pass | started children are joined: `media_player.rs` test `the_opener_gets_one_url_of_the_checked_file`, `links_tests.rs:417` and `:445` handles |
| AC-6 | pass | opener only: `media_player.rs:59-96` check and URL, `links.rs:773` spawn; compiled, runtime: pending gate |
| AC-10 | pass | copy store only: `media_copy.rs:104` copy, `:138` remove_all, `:147` sweep; compiled, runtime: pending gate |
| SEC-1 | pass | `media_player.rs:59`: one `vr_core::open_regular`, 12 bytes read; test `only_a_real_video_is_handed_on` (pending gate) |
| SEC-9 | pass | `media_player.rs:77` magic list, `:121` pause; read against the threat model 12:32 |
| SEC-10 | pass | `media_player.rs:87` URL bytes, `links.rs:751` absolute PATH only, `:773` cwd `/`, null stdio, process group |
| SEC-11 | pass | `media_copy.rs:183` private_dir, `:331` O_EXCL O_NOFOLLOW 0600, `:337` own folder without links |
| SEC-12 | pass | `media_copy.rs:25` 256 MiB, `:232` oldest first, `:138` removal, `:147` sweep by lock; the calls at quit and start are MP-4B |
| SEC-15 | pass | this task prints nothing to the screen; `CopyError::Io` / `LaunchError::Failed` texts are noted for MP-4B to sanitize (`## API for MP-4B`) |

n-a: BASE-8 (no new dependency, no Cargo.toml change) · BASE-10 (merged into COST-26) · BASE-12, BASE-13 (nothing written outside the repo, nothing untracked deleted) · BASE-17, BASE-22 (no toolchain change, no new config or key names) · BASE-20 (nothing removed) · BASE-21 (no secrets) · BASE-23 (no new way to reach the feature; MP-4B wires the screen)
n-a: BASE-25 (batch mode: the brief forbids clippy here, the guard runs at the gate) · BASE-26, BASE-28, BASE-36, BASE-39 (no rewrite, third-party code, app scope or schema)
n-a: BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-41, BASE-43 (no browser, shared app data, container, other environment, outward write, credential or access rule)
n-a: BASE-34 (no step was refused) · BASE-35, BASE-45, BASE-52 (leader records, no new criterion) · BASE-37, BASE-47, BASE-48 (no runtime defect, computed value or machine state reported) · BASE-42, BASE-44, BASE-53, BASE-55 (no test settings, fakes, stored server value or screen)
n-a: BASE-46 (no runtime evidence claimed, left to the gate) · BASE-49 (no program probed) · BASE-50 (developer, not verifier) · BASE-51 (no temporary experiment)
n-a: COST-4, COST-9 (merged) · COST-6, COST-7, COST-13 (no audit, page read or throwaway script) · COST-10, COST-11, COST-15, COST-18, COST-26, COST-28 (no test or e2e run in batch mode, no goldens)
n-a: COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules) · COST-17, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-30 (no images, sweep, re-check, long run, load or review)

DONE MP-4A
