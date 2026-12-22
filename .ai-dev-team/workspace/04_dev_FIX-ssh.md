# FIX-ssh pictures and videos of a server after a reconnect

## Progress
- 14:25 start; 14:29 findings and code read, design chosen; code and tests written
- first test run: 6 of 8 green, two faults of the tests themselves fixed (absolute link target, wait for a notice that the second drop replaces)
- 8 of 8 green; three red runs with mutations; files restored from copies (`cmp` same); then fmt, clippy and the final test run

- Files changed: crates/vr-remote/src/fs.rs, crates/vr-ide/src/{place_jobs.rs,places.rs,remote/lifecycle.rs}, crates/vr-ide/src/lib.rs (one mod line)
- Tests added: crates/vr-ide/src/media_reconnect_tests.rs (8)
- Deviations: none
- Out of scope: none

## Findings
1. fixed. `place_jobs::recheck_media_tabs` runs at `RemoteEvent::Reconnected` (lifecycle.rs) and at the end of `refill_ssh` (places.rs). Every media tab of the place is set to read again when shown, so the shown tab, a hidden tab at its next show and the player never use the old version; one job asks the server which files are gone or back, for the marks. An unchanged file answers `Same`: no decode, no notice.
2. fixed. `RemoteFs` keeps the version last seen of files read as a picture or video in a map of its own; `changed_docs` compares with it instead of an older text token. The version a text save expects is never touched. The changed list now names pictures and videos too, once per change.

## Decisions
- "Open as Picture" of a server file reads through `read_bytes`, not `read_media`: when the switch is refused the text stays, and its change must still be told. A link out of the folder still goes through `read_media`.
- The job of the marks holds no file, so it delays no open or save. A mark that would change is asked again through `recheck_at`, because the answer may be older than a watcher event.
- After a manual connect the file system is new and knows no versions: content and marks are put right, no "changed" notice.

## Failure cases
- the re-check runs before the link can answer: test media_reconnect_tests.rs::a_link_lost_again_during_the_look_leaves_it_to_the_next_reconnect
- a second drop during the re-check: the same test
- many tabs asked at once: test ::thirty_pictures_are_asked_for_in_one_job_that_starts_no_read_of_a_hidden_one
- a tab closed or renamed meanwhile: test ::a_tab_closed_or_renamed_during_the_look_gets_no_answer_of_another_file
- a save that loses its conflict check: test ::an_svg_whose_switch_to_the_picture_was_refused_is_still_told_and_saved_as_text
- a test that misses the real route: the tests run the real `Supervisor` with an in-process helper, and `refill_ssh`; no watcher runs while a file changes
- a test bound to a short real time: waits end on events or on a held link; 30 s only bounds a hang; the 2 s video pause is passed by the time given to `tick`

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| ask one media tab, mark it | place_jobs.rs `recheck_at`, media.rs `checked` | both reused |
| supervised place in a test | media_tests.rs, remote_lifecycle_tests.rs, vr-remote tests/reconnect.rs | `testkit::remote_at`, `life_with`, `quiet`, `show`, `by_len` reused; the connector that serves a new helper is new (the one in vr-remote is in its own test binary, `Fx` of media_tests.rs is private to that file) |
| move entries on a rename | fs.rs `move_docs` | its body made generic (`move_entries`) for both maps |

## Readers
Read in the code; tested where a test is named.
- `sh.docs` (version a save expects): `save_own`, `AsSeen`, `check_doc`, `reload_doc`, `resend_lost_saves` unchanged; `read_media` and `seen` never write it.
- `sh.media`: written by `read_media`, updated by `seen` for known files, removed by `set_token` (the file is text again), moved by `move_docs`; read only by `changed_docs`.
- `RemoteFs::seen` callers: place_jobs.rs saves and checks, changes.rs. They only refresh an entry that exists; the result can at most drop a notice, never a re-read, which does not depend on the list.
- `FilesChanged`: only `lifecycle::apply` -> `files_changed`; it names open tabs and calls `recheck_at` (media branch first, SEC-MP-14).
- `Reconnected`: `lifecycle::apply` only; the supervisor sends it after `FilesChanged` in every full cycle, also after Retry.
- `refill_ssh`: remote/mod.rs `add_place`, ssh_conn/registry.rs: both manual connects.

## Self-review
- Hidden tab: `checked` only sets `load`; the read starts in `ensure`, which only a frame calls (30-tab test: one read).
- Deleted tab: keeps its mark until the server says the file is back (tested).
- Link out of the folder: the server gives no version for it, so no notice and no mark for a hidden tab; the content is read when shown (tested).
- Left: an SVG opened as text at the very moment its picture is still being read can leave the picture's version noted; if that version is newer than the text's and the link drops before the watcher tells, that change is not named. A save still conflicts, since the text's own version is untouched.

## Commands
Green, then red with mutations (qa-artifacts/FIX-ssh/{green,redA,redC,redB}.log):
```
green: test result: ok. 8 passed; 0 failed; finished in 0.52s
redC (as before the fix: no re-check, no version map): 1 passed; 7 failed
  pictures_changed_or_deleted…: Alone (old picture shown)
  a_video_changed…: Alone, left: the old bytes, right: the new bytes
  an_svg_that_was_text_before…: left: ["a.svg"] right: [] (read by the tab)
redA (no re-check, version map kept, switch through read_media): 2 passed; 6 failed
  pictures…: Connect   a_video…: Connect   a_picture_behind_a_link…: Alone
  an_svg_whose_switch…: left: [] right: ["a.svg"]
redB (marks not asked, `seen` not noted): 5 passed; 3 failed
  pictures…: Connect left: InSync right: DeletedOnDisk
  an_svg_that_was_text_before…: heard of while hidden, left: ["a.svg"] right: []
```
After the last edit (order of the mod lines in lib.rs), 15:15:
```
cargo fmt --all --check: exit 0
cargo clippy -p vr-remote -p vr-ide --all-targets --locked -- -D warnings: exit 0
  Finished `dev` profile [unoptimized] target(s) in 11.98s
cargo test -p vr-ide --lib --locked -- media_reconnect_tests: exit 0
  test result: ok. 8 passed; 0 failed; 0 ignored; 0 measured; 2219 filtered out; finished in 0.50s
```

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | five source files and one test file; every change serves finding 1 or 2 |
| BASE-2 | pass | `WorkspaceFs`, `RemoteEvent` and the wire protocol unchanged; the new map in fs.rs is private |
| BASE-3 | pass | redA, redB, redC under Commands: each of the 8 tests red at least once, through `Supervisor` and `refill_ssh` |
| BASE-4 | pass | output under Commands, whole logs in qa-artifacts/FIX-ssh/ |
| BASE-5 | pass | test and clippy through run-heavy.sh; nothing left running |
| BASE-6 | pass | fs.rs, place_jobs.rs: English, at most 3 lines, no history |
| BASE-9 | pass | place_jobs.rs `recheck_media_tabs`: tab looked up again by path, a mark asked again before it changes |
| BASE-11 | pass | experiments undone with cp from copies |
| BASE-14 | pass | long runs as background tasks, read once at their end |
| BASE-15 | pass | nothing had to be stopped |
| BASE-16 | pass | Reuse table; `recheck_at` and `checked` do the work per tab |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | notes begun 14:29 before the first change, times from date |
| BASE-23 | pass | tests loop over both ways back for picture, link out, video; SVG over the automatic one, the only way with a changed list; shown and hidden tabs |
| BASE-24 | pass | only git status, diff, log, ls-files |
| BASE-25 | pass | clippy and fmt quoted above |
| BASE-27 | pass | media_reconnect_tests.rs `server`: every path in two temporary folders |
| BASE-32 | pass | D-MP-3 SVG goes on as a picture; D-MP-9 no decode for a hidden tab (30-tab test); D-MP-12 Go to Line not touched |
| BASE-37 | pass | redC is the state before the fix: old picture, old video bytes, false "a.svg" notice; green after |
| BASE-38 | pass | rustfmt on own files only |
| BASE-42 | pass | waits end on events or a held link; 30 s only bounds a hang |
| BASE-47 | pass | Readers section |
| BASE-51 | pass | cmp of the four mutated files with their copies: same |
| BASE-54 | pass | logs and copies in qa-artifacts/FIX-ssh/, build in the named target dir |
| BASE-56 | pass | one function, one map; no option or trait added |
| COST-1 | pass | wrapped, one target dir |
| COST-3 | pass | no polling |
| COST-5 | pass | all background tasks ended |
| COST-8 | pass | reads batched; mutations by perl -pi, edits by the Edit tool; the new test file written from the shell |
| COST-16 | pass | logs in qa-artifacts/FIX-ssh/ |
| COST-26 | pass | only media_reconnect_tests run |
| COST-31 | fail | Failure cases worked out before the code, but written into the notes after the tests; Self-review before DONE |
| AC-5 | pass | ::pictures_changed_or_deleted…: 5 decodes, not 6; ::thirty_pictures…: one read |
| AC-10 | pass | ::a_video_changed…: cover and player use the private copy of the new version |
| AC-11 | pass | ::pictures_changed_or_deleted… for both ways back: new content, mark with the last picture |
| SEC-12 | pass | ::a_video_changed…: two versions, two copies |
| SEC-14 | pass | ::an_svg_that_was_text_before…: still a read-only picture tab without text after six reconnects |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | only bob@devbox, a.png and the like |

## Round 1
- 15:26 start; review, brief and all callers read; failure cases below written before the code

### Failure cases (round 1)
- 30 changed, deleted or returned pictures: test media_reconnect_tests.rs::thirty_changed_deleted_or_returned_pictures_never_start_more_than_one_job
- a picture whose tab is closed is asked for: test ::the_reconnect_asks_for_no_picture_and_the_look_for_no_closed_one
- versions kept without end: test vr-remote fs.rs::fs_viewed_versions_are_capped_and_the_longest_unused_goes
- a link out whose target is gone and comes back, shown and hidden: test ::a_picture_behind_a_link_out_is_marked_and_put_right_when_its_file_goes_and_comes_back
- the folder is gone at a manual connect, also for a tab that already waited to read: test ::the_last_picture_stays_marked_when_its_folder_is_gone_at_a_connect
- a tab of a folder that is not open any more, which nobody knows to be deleted: test ::a_picture_of_a_folder_that_is_not_open_any_more_stays_as_it_is
- a declined question comes back; opening the file again asks: test ::a_declined_link_is_asked_about_only_when_the_file_is_opened_again
- a picture read ends after the file became text: test vr-remote fs.rs::fs_a_picture_read_that_ends_after_the_file_became_text_notes_no_version
- a notice dropped silently because the shown tab read the new version first: test ::a_change_the_shown_tab_read_before_the_look_is_still_named
- an answer after the tab changed: the test of the round before, ::a_tab_closed_or_renamed_during_the_look_gets_no_answer_of_another_file
- a claim not released on one path: n-a, no new claim; the confirming job holds its files as a job key, released when the job leaves the list

### Handover (round 1, context limit)
State: no source or test file was changed in round 1; the four files are those of commit 87e1101a. No command was run, no background task is running. Everything below is design from reading, not tested. Existing copies in qa-artifacts/FIX-ssh/*.orig are of the time BEFORE 87e1101a: do not restore from them; make new ones in qa-artifacts/FIX-ssh/round1/.

Confirmed by reading
- Finding 4 is real: remote/mod.rs `poll_handover` -> `open_each` (NotFound / NotDir folder goes to `missing`) -> `add_place` -> `refill_ssh(id, new, missing)`. The other caller, ssh_conn/registry.rs, always passes no missing folder and one open folder. The read then fails with `NotInRoot` (io kind PermissionDenied) -> media.rs `read_failure` -> `Failure::Other` -> picture replaced.
- It also happens when the tab already waits to read (`Tab.load` set by a watcher event while hidden, or a job in flight at the drop), which place_jobs.rs cannot clear: `load` is private to media.rs. So not setting `load` is not enough; see fs.rs point 4.
- close_doc is in app.rs and `Tab.seen` / `Tab.body` are private in media.rs, so vr-ide cannot tell `RemoteFs` of a closed tab from the allowed files. `media::message(app, i) == app.t("media.outside")` is the way to see `Failure::Outside` from place_jobs.rs.
- Existing tests in media_tests.rs and media_svg_tests.rs call `files_changed` alone for a media tab and expect it to be read again, so `files_changed` must not just skip media tabs.
- The supervisor always sends `FilesChanged` (if any) and then `Reconnected`.

Design, fs.rs
1. `changed_docs` compares text tokens only, as before 87e1101a, and leaves out paths in the `media` map (an SVG that went on as a picture keeps an old text token). So no picture, open or closed, is hashed before `resend_lost_saves` and `Reconnected` (finding 2). Collect the paths of `media` first: never hold two of the locks.
2. `media: HashMap<PathBuf, Viewed>`; `Viewed { seen: Option<(generation, Option<Token>)>, before: Option<Option<Token>>, used }`. `note(generation, now)`: ignore an older generation; when the generation is newer, `before` = the version `seen` held; then set `seen`. The generation is that of the `Live` the request used: `read_max` and `hash` take the `&Live` (`live.parts()` gives it).
3. `seen()` notes the version of a known path and sets a thread-local, read with `pub fn take_changed_away() -> bool` (same pattern as `take_listed`): `before` is known and differs from now. `PlaceFs::seen` calls on the same thread. No trait or wire change. `before` survives a read by the shown tab, so that change is still named.
4. `open_root` notes a folder answered with NotFound / NotDir in a set, and removes it on success. `read_media` of a path in no open root but below such a folder fails with `RpcError::NotFound` -> `Failure::Gone`: picture kept, marked deleted. Only `read_media`; `hash`, `seen` and saves stay as they are.
5. Finding 6: `read_media` puts the (empty) entry in before the read and afterwards notes only into an entry that is still there; `set_token` removes it.
6. Bounded: at most 4096 entries; a new one drops the one unused longest (`used` set by a read and by `note`). A dropped entry costs only the "changed" notice of that file, never its content or mark.

Design, place_jobs.rs
1. `recheck_media_tabs(app, place)`, for each media tab of the place: folder open (`workspace_of(..).root_of(&path)`, not `.on(`, which the place audit counts) -> goes on the list unless it shows `media.outside` (finding 5); below `SshWorkspace.missing` -> `media::checked(app, i, true, true)`; in no open folder -> untouched. Then `look(app, place, list)`. places.rs needs no change.
2. `look`: `checked(app, i, false, true)` for tabs not marked deleted, then ONE job without keys: `fs.seen` per path and `take_changed_away()`; only a disconnected error is dropped, any other counts as "not gone" (finding 3). Answer: one notice `rfile.changed_list` with the changed files of tabs still open, sorted by name (existing tests expect "gone.png, hidden.png, shown.png"), then ONE confirming job for all wrong marks.
3. Confirming job: keys = those paths; `blocked` -> `defer` itself; asks `seen` for each, applies to `find(..).filter(media::is)` with the same match as `recheck_media` (share it). So at most two waits of 300 ms, whatever the number of tabs.
4. `files_changed`: names every open path as now, `recheck_at` only for text tabs, one `look` for its media tabs.

Tests: the list above. Hints: hold a job with `RemoteFs::set_locate_hook` that blocks when the thread name is "vr-place-job" (`ServerHandle::cut` before `refill_ssh` would hang `rewatch_place_tabs` on the UI thread); `place_jobs::answered` tells that the look has its answer before it is applied, so the hook can hold the confirming job too; assert `pending <= 1` at each stage. Closed pictures: log the paths of the hook until `Reconnected`. Finding 6: unit test in fs.rs, hook blocks the picture's read, `open_doc` ends, release, join, change the file, `changed_docs()` must name it. The fixture `away` needs its Connect half as an own function that takes the folders and `missing`, and calls `open_root` for each folder as `open_each` does.
place_audit_tests.rs: the number of marked lines in place_jobs.rs stays 2 (guarded).

Out of scope, seen while reading
- app.rs `apply_place_event`, `FsEvent::Rescan`: one `recheck_at` per open tab, each its own wait. During a drop they fail at once; with a live link (event flood) they can wait one after the other.
- places.rs `rewatch_place_tabs`: one short round trip per tab on the UI thread at a manual connect, text tabs too.

Left: all code, all tests, red proofs, fmt, clippy, the changed compliance rows (AC-11, BASE-3, BASE-4, BASE-23, BASE-47, BASE-51, COST-31 and the Readers and Decisions sections above, which still describe the state of 87e1101a), last line DONE.
unverified: nothing compiled in round 1.

HANDOVER FIX-ssh
