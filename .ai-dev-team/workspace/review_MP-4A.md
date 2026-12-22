APPROVED MP-4A (round 1)

Round 0 below asked for changes; the state after the fixes is in `## Re-check round 1`.

Round 0 scope: commit e7bcbe3d, read at the commit. Nothing was built or run; every statement comes from reading. Counts then: 0 blocker, 2 major, 3 minor.

## Findings

[fixed in round 1, was major] crates/vr-ide/src/media_copy.rs:153 — CWE-73 the sweep deletes files the store did not make (SEC-12)
Data path: any folder name starting with `media-` in `<base>/vr-ide` -> `sweep_one` -> `remove` -> unlink of every entry.
Scenario: `~/.cache/vr-ide/media-backup/notes.txt` exists, made by the user or by another vr-ide version (`~/.cache/vr-ide` already holds other data, vr-remote/src/builds.rs:96). It has no `lock` file. The sweep creates one (`CREATE`, line 353), so the lock is always free, and then deletes `notes.txt` and every other plain file in the folder. SEC-MP-12 allows only folders "whose lock is free"; here no lock existed. The store's names are narrower (16 hex digits; `lock`, `video-<n>.<ext>`), but nothing checks them. The test at line 620 even expects a hand-made `media-old` to go.
Likelihood: low, someone has to use that prefix there. Filed as major because the loss is silent and permanent.
Fix: in `sweep`, accept only `media-` + 16 lower-case hex digits. In `sweep_one`, list the entries before the lock file is created and return when one is neither `lock` nor `video-<digits>.<video extension>`. An empty folder of a killed start still goes.
Test: `media-backup/notes.txt`, and `media-0123456789abcdef/` holding `lock`, `video-1.mp4` and `notes.txt` -> both untouched, no lock file added. Rename `media-crashed`, `media-nolock` and `media-old` in the present test to hex names. The planted link `video-2.mp4` there keeps a store-shaped name and still goes.

[fixed in round 1, was major] crates/vr-ide/src/links.rs:780 — a started opener is left unreaped and reported as failed when its thread cannot start (SEC-10)
Scenario: the user is at the thread or process limit. `cmd.spawn()` succeeds, then `Builder::spawn` returns an error. The closure is dropped with the `Child`, and dropping a `Child` does not wait. `launch` returns `Failed` although the player opens; the ended opener stays a zombie until vr-ide ends, and it counts against the same limit. The user reads "failed", clicks again and gets a second player.
Likelihood: low. The order is older than this task, but the task rewrote the function and gave it a second caller. Major by the brief's rule for a child left behind.
Fix: start the thread first and hand it the child:
```rust
let (tx, rx) = std::sync::mpsc::channel::<std::process::Child>();
let waiter = std::thread::Builder::new()
    .name("vr-link-open".into())
    .spawn(move || rx.recv().ok()?.wait().ok())?;
let _ = tx.send(cmd.spawn()?);
Ok(waiter)
```
When `cmd.spawn()` fails, `tx` is dropped and the thread ends.
Test: the present opener tests cover the normal path, and `a_missing_or_broken_opener_is_told_apart` the failed start. A refused thread cannot be forced in a unit test; the order of the two calls is the proof.

[fixed in round 1, was minor] crates/vr-ide/src/media_copy.rs:251 — a full runtime folder is not answered by freeing the store's own copies (SEC-12, AC-10)
Scenario: `$XDG_RUNTIME_DIR` is usually a tmpfs of 10 % of the memory, so it is smaller than 256 MiB on a machine with less than about 2.5 GB, or it is filled by other programs. `write` answers `StorageFull`; `add` returns it while up to 256 MiB of old copies stay. Further new videos give the same error until vr-ide restarts or room appears elsewhere. The error is reported, nothing is lost, and it needs a small or nearly full runtime folder.
Fix: on `Errno::NOSPC` / `DQUOT` delete the oldest copy and try again until none is left, then return the error.
Test: make the write step fail with `StorageFull` once while one old copy exists -> the old copy is gone, the new one is there.

[fixed in round 1, was minor] crates/vr-ide/src/media_copy.rs:138 — `remove_all` has no time limit on the exit path
Scenario: no runtime folder, the cache is on a network home that hangs while a worker writes a copy. The worker holds the mutex, so `remove_all`, and `Drop` too, wait without end: quit and SIGTERM do not finish. The notes list this as a limit. The session keeper has the same problem solved with `DROP_WAIT` = 1 s (session.rs:766).
Fix: MP-4B should call it on a thread and wait at most about 1 s; the sweep of the next start takes what is left. `Drop` must not wait again after that, so the bound is best placed in the store itself.
Test: hold the state mutex on another thread -> the exit call returns within the limit.

[fixed in round 1, was minor] crates/vr-ide/src/media_copy.rs:592 — the lock test can fail by chance (BASE-3)
Scenario: `drop(sweeper)` only closes the file. A child that another test forks at that moment shares the open file, and so the lock, until it execs. `hold(&lock)` then gives `WOULDBLOCK` instead of `NOENT`. Many tests of this binary start processes in parallel; the comment above `unlock` in session.rs describes this same trap.
Fix: `sweeper.unlock().unwrap()` before the drop.
Test: the changed test itself.

## Notes for MP-4B and the gate, not findings
- `Store::new()` and `Default` read the real environment also under `cfg(test)`. An `App` built in a test must get `Store::at(tempdir)`, or a start-up `sweep` works in the real runtime and cache folders (BASE-27).
- `a_copy_is_private_whatever_the_umask_and_named_by_the_store` returns early where `unshare` is refused, as in a default container. The gate must look for "skipped:" in the output: a green run there proves no mode and no name.
- After `remove_all` the store is closed for good. Call it only after the point of no return of a quit or reload.
- The developer's decisions D1..D6 are sound. D7 is right for the race; its "creates a missing lock file" part is what the first finding limits.

## What was checked and holds
- Create against sweep: `O_EXCL`, then flock, then the link count. Each order of creator, sweeper, second sweeper and `remove_all` ends with one owner or a new name; a lock file made between unlink and rmdir makes the rmdir fail and the later holder cleans up.
- Links: `vr-ide`, `media-*`, `lock` and the video name are all opened or deleted relative to a descriptor with no-follow; `unlinkat` removes a link, not its target.
- Descriptors: all are owned and close-on-exec; `Dir::read_from` opens its own. The one `unsafe` splits only the file-system attributes of a thread that then ends.
- Eviction: a reader keeps its open file. A path evicted before use gives `NotFound`, for which the notes state the way back.
- Check and use: the check and the player follow the same path; a swap in between is an accepted risk of the threat model.
- URL: built from raw bytes, `..` and relative paths refused.
- Ordinary links: same argument, `BROWSER` still removed, same error text; new are the folder `/` and the absolute lookup, both asked for by SEC-MP-10.

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/links.rs | read |
| crates/vr-ide/src/links_tests.rs | read |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-ide/src/media_copy.rs | read |
| crates/vr-ide/src/media_player.rs | read |
| .ai-dev-team/workspace/04_dev_MP-4A.md | read |

For `links.rs`, `links_tests.rs`, `lib.rs` and `place_audit_tests.rs` the whole diff was read, not the unchanged rest.

## Rule check MP-4A
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the commit holds the six code files of the task and its notes; `lib.rs` gets two `mod` lines |
| BASE-2 | pass | links.rs:773 takes `&Path` and `&OsStr`; `opener()` gives a path from absolute folders only |
| BASE-3 | pass | each behaviour has a test and the proof table's reasons fit the code; the chance failure at media_copy.rs:592 is a minor finding |
| BASE-6 | pass | every added comment line read: English, at most 3 lines, no history; `rule-checks.sh comments` tags all of this task's lines `other`, none `history` or `long-block` |
| BASE-9 | pass | media_copy.rs:105 extension and :106 size before any disk use; media_player.rs:59 path and content |
| BASE-16 | pass | `private_dir`, `open_regular`, `kind_of` and `spawn_opener` reused; the PATH lookup copy is known |
| BASE-23 | pass | search for `spawn_opener`: links.rs:709 and media_player.rs:56, both on the new types |
| BASE-27 | pass | the tests use `Store::at(tempdir)`; `launch` and `open_url` only record under test |
| BASE-32 | pass | D-MP-2 kept: no playback, no ffmpeg in the diff |
| BASE-56 | pass | no unused option; the lock check and the retry each serve a named race |
| AC-6 | pass | opener part: content check, URL, typed errors; the screen part is MP-4B |
| AC-10 | pass | copy part: private file, reuse, removal, sweep of leftovers; the calls at start and end are MP-4B |
| SEC-1 | pass | media_player.rs:62 `vr_core::open_regular` (stat, non-blocking open, check on the descriptor), then 12 bytes |
| SEC-9 | pass | media_player.rs:77 has exactly the listed starts; `Limiter` gives the 1 s pause; session restore is MP-4B |
| SEC-10 | fail | links.rs:780 child not reaped when the thread fails; URL bytes, lookup, folder, streams and group are right |
| SEC-11 | pass | media_copy.rs:185 `private_dir`, :309 mode 0700, :332 exclusive no-follow 0600, :278 unlink after a failed write |
| SEC-12 | fail | media_copy.rs:153 and :353 sweep takes folders and files that are not the store's; bound, reuse and lock are right |
| SEC-15 | pass | nothing is printed here; the raw error texts are marked for `sanitize` in the type's comment and the notes |
| USER-21 | pass | the diff has only `example.com` and invented paths |

Verdict of round 0: changes requested.

## Re-check round 1

Commit d48b5fb8, read at the commit; only the five findings and this round's diff. Nothing was built or run: the new tests are judged by reading and still have to pass at the gate. Counts: 5 fixed, 0 new findings.

### Findings of round 0
| Finding | State | Evidence |
|---|---|---|
| 1 major, sweep deletes foreign files | fixed | media_copy.rs:387 exact folder name; :405 every entry must be a regular file with a store's name, the lock file empty; :420 opens the lock file without creating it; :425 a folder without one goes only by `rmdir`, so only when empty; :438 `remove` deletes copy names and `lock` only. 18 look-alike folders are compared before and after (:791) |
| 2 major, opener left unreaped | fixed | links.rs `spawn_opener_on`: the thread starts first, then the child. No thread: nothing started. Failed start: its own error comes back, the sender is dropped and the thread ends. The refused start is tested with a stack of 2^62 bytes |
| 3 minor, full runtime folder | fixed | media_copy.rs:269 frees the oldest copy and writes again on `StorageFull` / `QuotaExceeded`; other errors cost no copy (test :627) |
| 4 minor, exit without a time limit | fixed | media_copy.rs:145-169 removal on its own thread, wait of at most 1 s; the closed flag is outside the mutex |
| 5 minor, lock test fails by chance | fixed | media_copy.rs:712 unlocks before it checks |

### The places asked about
- Late copy after closing: the flag is set before the removal thread takes the mutex, and `copy` reads it under the mutex. A worker is refused, or its copy is finished first and then removed.
- `Drop` or a second call after `remove_all`: `swap` returns true, no second wait and no second thread.
- Process end during the deletion: copies go first, the lock file after them, the folder last. Each cut leaves a state the next sweep takes: a lock file with some copies, or an empty folder.
- A second IDE sweeping meanwhile: it finds the lock held, or an unlinked lock file (link count 0), or no lock file and an empty folder. In the last case one of the two `rmdir` calls fails, with no harm.
- A store being created: `rmdir` before the lock file exists gives the creator `NOENT`; a sweep that locks first gives it `WOULDBLOCK` or link count 0. All three make it take another name. Once the creator holds the lock, the sweep leaves the folder.
- File added between the entry check and the deletion: only copy names are deleted, so a foreign file stays and keeps the folder.
- Eviction on a full disk: an open copy stays readable. A path handed out but not opened yet can go, also the newest one when nothing else frees enough room; the caller then gets `NotFound`, for which the notes state the way back.

### Decisions
- D7 (changed), D8, D9: sound. They keep the rule of SEC-MP-12 and are stricter than the fix asked for.
- D10: accepted. Without a thread the copies stay in a 0700 folder until the next start; deleting on the caller could hang the exit.

### Note for MP-4B, not a finding
- When a full disk evicts a copy just handed to the opener, `launch` has already returned success and the player reports a missing file. Only the opener's exit status can show it (D5).

### Files read
| File | State |
|---|---|
| crates/vr-ide/src/media_copy.rs | read |
| crates/vr-ide/src/links.rs | read (this round's diff) |
| crates/vr-ide/src/links_tests.rs | read (this round's diff) |
| .ai-dev-team/workspace/04_dev_MP-4A.md | read (`## API`, `## Decisions`, `## Fix round 1`, `## Rule compliance`) |

### Rule check MP-4A round 1
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | the commit touches three code files, all for the five findings, and two team files |
| BASE-3 | pass | each fix has a test that the old code would fail, by reading; the run is the gate's |
| BASE-6 | pass | added comment lines read: English, at most 3 lines outside the file header, traps and contracts, no history |
| BASE-9 | pass | media_copy.rs:405 every entry is checked before a sweep deletes; :109-115 name and size |
| BASE-16 | pass | `video_ext` serves both the copy name and the sweep's check; the bounded wait follows `DROP_WAIT` |
| BASE-27 | pass | temp folders only; the new opener test starts no program |
| BASE-32 | pass | D-MP-2 kept; D7 changed and recorded, D8..D10 added |
| BASE-56 | pass | `spawn_opener_on` and `exit_wait` exist for the failure tests; no other new option |
| AC-6 | pass | opener part: true error on a failed start, nothing started without a reaper |
| AC-10 | pass | copy part: removal at the end within 1 s, leftovers taken by the next sweep |
| SEC-9 | pass | media_player.rs is not in this round's diff; content check and pause as in round 0 |
| SEC-10 | pass | links.rs `spawn_opener_on`: reaping thread before the child; folder, streams, group and `BROWSER` unchanged |
| SEC-11 | pass | media_copy.rs:210 `private_dir`, :349 mode 0700, :372 exclusive no-follow 0600, :312 unlink after a failed write |
| SEC-12 | pass | media_copy.rs:266 bound, :284 oldest first, :145 removal, :415 sweep of own folders with a free lock, or empty ones |

APPROVED MP-4A (round 1)
