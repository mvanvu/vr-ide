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
