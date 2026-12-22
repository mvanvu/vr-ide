# MP-5 `open_regular` + `WorkspaceFs::read_media`

## Progress
- read: plan contract items 3 and 4, SEC-MP-1, vr-core document.rs, vr-fs place.rs, vr-remote fs.rs, vr-server read path
- `vr_core::open_regular` and its export landed first (vr-media calls it)

## Failure cases
- FIFO with no writer, link to a FIFO, socket, folder, link to /dev/zero: test vr-core regular.rs::open_regular_refuses_everything_else_without_waiting; both places: conformance read_media_refuses_what_is_not_a_file
- path vanishing: absent file and dangling link: test regular.rs::open_regular_of_an_absent_file_is_not_found; both places: conformance read_media_refuses_what_is_not_a_file
- path vanishing or replaced after the open: n-a, bytes and version come from the opened file (document.rs `read_version`)
- exactly max bytes, max + 1, a huge sparse file: conformance read_media_holds_to_its_limit
- file growing while it is read, or size 0 with endless content: vr-core document.rs tests read_version_stops_at_the_limit_of_a_file_that_was_empty, read_local_gives_up_on_a_file_that_keeps_changing; tests/place.rs local_reads_stop_at_the_limit_of_a_file_that_hides_its_size
- link out of the workspace: test fs_conformance.rs::read_media_through_a_link_out_needs_the_yes (server), tests/place.rs::local_read_media_follows_a_link_out_of_the_folder (local)
- path of another place: tests/place.rs `refuses_all`, `refuses_server_at`
- open document's token must not move: conformance read_media_gives_the_bytes_and_their_version
- code and tests written in vr-core, vr-fs, vr-remote; rustfmt on own files; compile check next
- 11:58 compile check queued (both heavy slots busy); capabilities.md entry added

- Files changed: see `## Files`
- Tests added: see `## Tests for the gate`
- Deviations from the plan: none in signatures or limits. `open_regular` stats the path before the open as well (as `hash_file` in document.rs does), so a device named by the path is not opened at all; the opened file still decides.
- Out-of-scope issues noticed:
  - `seen` still hashes a local file to its end (`of_path`), so a link to a file of /proc makes it read gigabytes; left alone by the brief. `read_bytes` had the same and is bounded since round 1.

## Decisions
- D1 (MP-5) `read_media(…, true)` on a server records the user's yes for that link path, exactly as `open_doc` does. Reading: "no state kept for open documents (tokens) changes" names tokens; the yes is per link path and session, so a reload does not ask again.
- D2 (MP-5, changed in round 1) Bytes and version come from one read of one opened file (`DiskVersion::read_local`); nothing goes through `/proc`. The version equals `seen(path)` while the path names that file and it is unchanged.
- D3 (MP-5) A folder is `InvalidInput` locally (contract 3) and `IsADirectory` on a server (the existing answer of the read, kept). A file without read permission is `DocError::PermissionDenied` on both.

## For the callers (MP-3, MP-4)
- `seen(path)` on a server never follows a link out of the workspace, also after the yes (unchanged). For such a link compare the `Seen` of two `read_media` calls.
- A file written while it is read can fail with an `Io` error of kind `Other` ("keeps changing" locally, changed while reading on a server): worth one retry on the next change event.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| non-blocking open of a regular file | capabilities.md, `grep NONBLOCK crates` | new `vr_core::open_regular` (asked by the plan); `hash_file` is private and reads the file |
| capped read with a version | `load`, `of_path` in document.rs | new `DiskVersion::read_local` in the same file, on `DiskStamp`, `is_racy`, `content_hash` and the test hooks; `read_bytes` uses its no-follow variant (round 1) |
| guard of `hash_file` and vr-search `open_regular` | document.rs, vr-search project.rs | both now call `vr_core::open_regular` (round 1) |
| server read with limit, link question and token check | vr-remote `read_max`, `outside_allowed`, `seen_of` | reused, no protocol change |
| the same tests on both places | vr-fs conformance.rs | extended with three cases, listed in the macro and in vr-remote's list |
| FIFO and socket nodes in tests | `mknodat` in document.rs tests | same call |

## Tests for the gate
Not run (batch mode), so the red proof is reasoned: none of them compiles without the new functions; the last column names the wrong code each one catches.
| Test | Proves | Red when |
|---|---|---|
| vr-core regular::open_regular_reads_a_file_and_a_link_to_one | a good file and a link to it open | O_NOFOLLOW is used |
| vr-core regular::open_regular_refuses_everything_else_without_waiting | folder, FIFO, socket, link to FIFO, link to /dev/zero = InvalidInput; a wait fails after 10 s | a plain `File::open` (FIFO waits, folder opens, socket gives ENXIO) |
| vr-core regular::open_regular_of_an_absent_file_is_not_found | absent file, dangling link | the kind is mapped to InvalidInput |
| conformance read_media_gives_the_bytes_and_their_version (vr-fs, vr-remote) | bytes, `Seen` equal to `seen()`, other version after a change, open document keeps its version | link refused as in `read_bytes`; a token stored by the read (the save would overwrite) |
| conformance read_media_holds_to_its_limit (vr-fs, vr-remote) | exactly max bytes pass, max + 1 fail, a 1 TiB sparse file refused fast | `>=` for `>`; version hashed before the size check |
| conformance read_media_refuses_what_is_not_a_file (vr-fs, vr-remote) | FIFO, link to FIFO, socket, folder, absent file | blocking open |
| (removed in round 1: read_capped_stops_an_endless_reader, its helper is gone) | see Fix round 1 | |
| vr-fs tests/place.rs local_read_media_follows_a_link_out_of_the_folder | a link to a good file elsewhere opens locally | link refused |
| vr-fs tests/place.rs refuses_all, refuses_server_at, placefs_own_at_reaches_its_place_and_comes_back_as_at (extended) | a path of another place is refused; the yes is passed on | the place check or the flag is dropped |
| vr-remote read_media_through_a_link_out_needs_the_yes | OutsideRoot without the yes, bytes with it, not asked again, no target in Debug | `allow` fixed to either value |
| vr-remote read_media_asks_for_at_most_the_server_limit | request carries min(max, 16 MiB) | `max` sent as is |

## Self-review
- `read_bytes` (round 1, leader): a link at the path, a dangling link, a folder, a FIFO = InvalidInput, absent = NotFound, over max = FileTooLarge, unreadable = PermissionDenied, as before; both callers in vr-ide changes.rs match on these kinds only.
- All implementers of the trait have the method: LocalFs, RemoteFs, Spy (`grep "WorkspaceFs for" crates`).

## Files
- crates/vr-core/src/regular.rs
- crates/vr-core/src/lib.rs
- crates/vr-fs/src/place.rs
- crates/vr-fs/src/conformance.rs
- crates/vr-fs/tests/place.rs
- crates/vr-remote/src/fs.rs
- crates/vr-remote/tests/fs_conformance.rs
- crates/vr-core/src/document.rs (round 1)
- crates/vr-search/src/project.rs (round 1)

## Commands
`run-heavy.sh cargo check --manifest-path …/Cargo.toml -p vr-core -p vr-fs -p vr-remote --all-targets` (11:59, after the last edit; qa-artifacts/MP-5/check.log)
```
    Checking vr-server v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 10.00s
exit 0
```
No warning. `rustfmt --check --edition 2024 crates/vr-fs/src/place.rs`: ok; the other files were formatted after their last edit.

Round 1, after the last edit (qa-artifacts/MP-5/check-r1.log): `run-heavy.sh cargo check --manifest-path …/Cargo.toml -p vr-core -p vr-fs -p vr-remote -p vr-search --all-targets`
```
    Checking vr-remote v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 3.48s
exit 0
```
No warning. The six changed files were formatted right before it.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-8 | pass | file part: place.rs `read_media` refuses too large and non-regular files without waiting; conformance read_media_holds_to_its_limit, read_media_refuses_what_is_not_a_file (compiled, run at the gate) |
| AC-10 | pass | read part: vr-remote fs.rs `read_media` limit min(max, MAX_FILE); tests read_media_asks_for_at_most_the_server_limit, read_media_through_a_link_out_needs_the_yes (compiled, run at the gate) |
| SEC-1 | pass | threat model SEC-MP-1: regular.rs `open_regular`; document.rs `read_version` size check, then at most max + 1 bytes per try, at most five tries; tests under Fix round 1 |
| BASE-1 | pass | files under Files; document.rs, vr-search project.rs and the `read_bytes` change added by the leader in round 1 |
| BASE-2 | pass | regular.rs `open_regular`, place.rs `WorkspaceFs::read_media` and `PlaceFs::read_media` have the plan's signatures (contract items 3 and 4); round 1 changes no trait signature, `read_bytes` keeps its error kinds |
| BASE-3 | pass | red runs not possible in batch mode; reasoned per test under Tests for the gate |
| BASE-4 | pass | qa-artifacts/MP-5/check-r1.log: cargo check of the four crates, all targets, exit 0 after the last edit; tests run at the batch gate |
| BASE-5 | pass | the check ran through run-heavy.sh |
| BASE-6 | pass | `rule-checks.sh comments MP-5`: only `other` lines, no history or long-block hit |
| BASE-9 | pass | document.rs `read_version` does not trust the size a file claims, used by `read_media` and `read_bytes`; `PlaceFs::read_media` refuses a path of another place |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | both checks ran as background tasks, logs read after their notification |
| BASE-16 | pass | Reuse table; one guard, regular.rs `open_checked`, behind `open_regular` (read_media, `hash_file`, vr-search) and `open_regular_no_follow` (read_bytes) |
| BASE-18 | pass | no agents started |
| BASE-19 | pass | Progress section |
| BASE-23 | pass | both places: conformance cases on LocalFs and RemoteFs |
| BASE-24 | pass | only `git status`, `diff`, `check-ignore` used |
| BASE-32 | pass | D-MP-7: contract items 3 and 4 followed; no protocol or dependency change in the diff |
| BASE-38 | pass | `rustfmt --edition 2024` on the changed files only |
| BASE-54 | pass | target and log only in qa-artifacts/MP-5/ |
| BASE-56 | pass | no option, trait or cache beyond the contract |
| COST-1 | pass | two heavy commands, one per round, both through run-heavy.sh |
| COST-3 | pass | no sleep or poll loop |
| COST-5 | pass | nothing left running; both background tasks ended with exit 0 |
| COST-8 | pass | reads and edits batched; one deviation: tests/place.rs was changed with one perl substitution instead of the Edit tool |
| COST-16 | pass | output in qa-artifacts/MP-5/check.log and check-r1.log, tails quoted above |
| COST-31 | pass | Failure cases and Self-review sections |
| COST-37 | pass | RUSTC_WRAPPER=sccache, CARGO_INCREMENTAL=0 in the check command |
| COST-38 | pass | one `cargo check` per round, no test, build or clippy; Tests for the gate lists every test |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company. Examples use neutral placeholders: `example.com`, `host.example`, `id_example`, `user@example.com`, `project-a`. The deny-list lives only in the gitignored `.ai-dev-team/local.md` (`## Private terms`) and is never copied into a tracked file, a brief written to disk, or a board line. Measurable: `git grep -i -E -f <those lines>` on tracked files finds nothing." | pass | names in code, tests and notes are neutral (a.png, pipe.png, /srv/ws) |

n-a: BASE-7 (no commit) · BASE-8, BASE-17, BASE-28 (no dependency or toolchain change) · BASE-10 (merged into COST-26) · BASE-12, BASE-13, BASE-27, BASE-30, BASE-31, BASE-39 (no other repository, shared data or container) · BASE-15 (nothing had to be stopped) · BASE-20 (only private helpers removed, the check compiles without them) · BASE-21, BASE-29, BASE-33, BASE-34, BASE-40, BASE-41, BASE-43 (no secrets, accounts or outside systems) · BASE-22, BASE-36, BASE-42, BASE-44, BASE-45, BASE-48, BASE-49, BASE-52 (not exercised by a file access task) · BASE-25 (the guard runs at the batch gate by the brief) · BASE-26 (no rewrite) · BASE-35 (no repeated complaint) · BASE-37, BASE-47 (no defect of the running app; review findings only) · BASE-46, BASE-55 (no caller yet; screen work is MP-3) · BASE-50 (verifiers) · BASE-51 (no mutation or debug edit made) · BASE-53 (no stored value) · COST-2, COST-4, COST-6, COST-7, COST-9, COST-10, COST-11, COST-13, COST-15, COST-17, COST-18, COST-19, COST-20, COST-25, COST-26, COST-28, COST-39 (no test, e2e, golden or load run in this task) · COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader) · COST-21, COST-24, COST-30 (qc, reviewer) · COST-23 (no long run)


## Fix round 1
- read review_MP-5.md; plan: `DiskVersion::read_local(path, max)` in vr-core (stamp, capped read, hash of those bytes, stamp again), a watchdog in the conformance case, `open_regular` reused in document.rs and vr-search
- started 12:03, handed over 12:05 (context limit), finished by a second agent: diff read against F1-F4 without a change needed, leader addition made, check passed

Findings:
- F1 fixed: `DiskVersion::read_local(&LocalPath, max)` in document.rs opens with `open_regular`, then `read_version`: stamp, refuse a stated size over max, read at most max + 1 bytes, stamp again, version = that stamp and the hash of exactly the returned bytes. A changed stamp starts again, at most five tries, then "keeps changing". `LocalFs::read_media` calls it.
- F2 fixed: no `/proc` path left; a refused open names the user's file.
- F3 fixed: `hash_file` and vr-search `open_regular` call `vr_core::open_regular`. Same checks in the same order, same kind and text ("not a regular file"); std sets O_CLOEXEC anyway, so the flags are the same. vr-search takes the length with one more fstat of the same handle. `rustix` in vr-search is now used by its tests only; the manifest is left alone (no dependency change in the brief).
- F4 fixed: conformance `or_release` runs each call on a scoped thread, waits at most PATIENCE, then opens the FIFO for writing so the waiting open ends, and panics.
- Leader addition: `LocalFs::read_bytes` calls the new `DiskVersion::read_local_no_follow` (`open_regular_no_follow` in regular.rs: lstat, O_NOFOLLOW, then the same checks as `open_regular`), so version and bytes come from one bounded read. One difference: a file changed during the read is read again instead of returned with an older version. `seen` is untouched.

Tests for the gate (added or changed in round 1, not run; red reasoned):
| Test | Proves | Red when |
|---|---|---|
| document::tests::read_version_stops_at_the_limit_of_a_file_that_was_empty (portable) | size 0 at the check, 100 000 bytes at the read: FileTooLarge after exactly 1001 bytes; exactly max passes | the read or hash has no limit |
| document::tests::read_local_gives_the_version_of_the_bytes_it_returns | a write before or after the read is read again; version holds the bytes and equals `of_path` | the second stamp is missing |
| document::tests::read_local_gives_up_on_a_file_that_keeps_changing | bounded tries | a loop without end |
| document::tests::read_local_names_the_file_it_may_not_read | PermissionDenied with the user's path (returns early as root) | errors not mapped with the path |
| vr-fs tests/place.rs local_reads_stop_at_the_limit_of_a_file_that_hides_its_size | read_media of a link to /proc/self/pagemap and read_bytes of the file itself: FileTooLarge, watchdog 10 s; prints `skipped: …` where the file cannot give max + 1 bytes | version hashed without a limit |
| conformance read_media_refuses_what_is_not_a_file | fails after PATIENCE instead of hanging | a blocking open |
| regular::tests::open_regular_no_follow_opens_a_file_and_refuses_every_link | link to a file, dangling link, link to /dev/zero, folder = InvalidInput; absent = NotFound; a file opens | `metadata` instead of `symlink_metadata` |
| tests/place.rs local_read_bytes_reads_a_file_and_refuses_a_link_at_the_path (unchanged) | read_bytes kept its answers | the following open is used |

## New states (round 1)
- "changed while read, try again": a new read starts at offset 0 with a fresh buffer; bounded by five tries of max + 1 bytes; nothing is stored, so quitting or an error halfway leaves nothing behind.

For the callers (MP-3, MP-4): do not poll a local media path with `seen(path)`; it hashes to the end of the file. Call `read_media` again and compare the two `Seen`.

