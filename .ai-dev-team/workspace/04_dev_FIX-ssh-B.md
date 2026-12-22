# FIX-ssh round 1, part B: media tabs after a reconnect
- start: read the handover, the review, the code named; code and tests written before the first build
- 1st build: code in place_jobs.rs and 9 new tests written; log round1/B-test1.log
- 1st run 132 passed, 1 failed (media_tests::the_real_decoder_draws_a_bitmap_and_reports_damaged_files), log round1/B-test1.log; next: red proofs in a copy of the tree (round1/tree, script /tmp scratchpad mut.sh)
- red proofs done (10 switched-off guards, logs round1/B-red-*.log), tree copy removed; next: final run, fmt, clippy (round1/B-final.log, B-clippy.log)

Files changed: crates/vr-ide/src/place_jobs.rs, crates/vr-ide/src/media_reconnect_tests.rs. Nothing else.

## Findings
- 1 fixed: `recheck_media_tabs` asks for all files in one job, `recheck_media` now takes a list and confirms all wrong marks in one job; `files_changed` starts no job for a media tab, because `Reconnected` always follows the list and looks at every one of them
- 3 fixed: `look_at` drops only a disconnected error; any other counts as "not known to be gone"
- 4 fixed: a tab below a folder of `SshWorkspace.missing` is marked deleted without a read, a tab in no open folder is left alone; a tab that already waited to read is covered by part A (`read_media` answers NotFound)
- 5 fixed: a tab that shows the text of the link question is left out of the look and of the changed list
- Simpler than the design: no separate look for `files_changed`; one `look_at` serves both jobs and the single check

## Behaviour to know
- A deleted mark behind a link out goes after a reconnect also when the target is still missing, because `seen` cannot tell; the tab's own read puts it back when it is shown. The single check does the same.
- Each reconnect starts its own look. Answers are held while a dialog is open, so several reconnects behind one dialog leave one waiting look each.
- A watcher event about a picture has a job of its own, as before.

## Failure cases
- 30 changed, deleted or returned pictures, both ways back: test media_reconnect_tests.rs::thirty_changed_deleted_or_returned_pictures_never_start_more_than_one_job
- a closed picture is asked for: test ::the_reconnect_asks_for_no_picture_and_the_look_for_no_closed_one
- a link out whose target goes and comes back, shown and hidden: test ::a_picture_behind_a_link_out_is_marked_and_put_right_when_its_file_goes_and_comes_back
- the folder is gone at a connect, also for a tab that waited to read, and comes back: test ::the_last_picture_stays_marked_when_its_folder_is_gone_at_a_connect
- a folder that is not open any more: test ::a_picture_of_a_folder_that_is_not_open_any_more_stays_as_it_is
- a declined question returns: test ::a_declined_link_is_asked_about_only_when_the_file_is_opened_again
- a notice dropped because the shown tab read first: test ::a_change_the_shown_tab_read_before_the_look_is_still_named
- an answer older than the file: test ::a_file_that_is_back_before_the_mark_is_confirmed_gets_no_mark
- a confirmation that overtakes an earlier check of the same file: test ::a_mark_is_confirmed_only_after_the_earlier_check_of_the_same_file
- an answer after the tab was closed or renamed: test ::a_tab_closed_or_renamed_during_the_look_gets_no_answer_of_another_file
- the link is lost during the look: test ::a_link_lost_again_during_the_look_leaves_it_to_the_next_reconnect
- a claim not released: n-a, no claim is added; the files of the confirming job are its job keys, which go with the job

## New states (round 1)
- the confirming job (at most one per look): a dialog open: held like every job; link lost: its files are left to the next reconnect; tab closed, renamed or turned into text: its answer finds no media tab; earlier job on a file: it waits

## Red proofs
Guards switched off one at a time in a copy of the tree (qa-artifacts/FIX-ssh/round1/B-mut.sh; the shared tree was not changed); logs round1/B-red-<name>.log. With all guards on: 17 passed.
| Guard off | Red |
|---|---|
| one-by-one (a job per wrong mark) | thirty_changed…: 30 pending, not 1 |
| no-confirm | a_file_that_is_back…, a_mark_is_confirmed…, thirty_changed… |
| drop-errors | a_picture_behind_a_link_out_is_marked… |
| any-folder | a_picture_of_a_folder…, the_last_picture… |
| no-missing | the_last_picture… |
| ask-again, ask-list | a_declined_link… (reconnect; list) |
| no-wait | a_mark_is_confirmed_only_after… |
| forget-before (fs.rs) | a_change_the_shown_tab_read… |
| hash-pictures (fs.rs) | the_reconnect_asks_for_no_picture…: 3 asked, not 0. Three more tests failed because this switch stops at their closed gate |

## Readers
| Changed | Read by | Result |
|---|---|---|
| `recheck_media` (list of paths) | `recheck_at`, `recheck_media_tabs` | LOCAL branch moved to `recheck_at`, unchanged |
| `files_changed` | remote/lifecycle.rs, tests | text tabs: same call of `recheck_at` as before |
| `recheck_media_tabs` | remote/lifecycle.rs, places.rs | no change needed there |

## Commands
- `cargo test -p vr-ide --lib --locked -- media_reconnect_tests media_tests media_svg_tests place_audit`: 132 passed, 1 failed: `media_tests::the_real_decoder_draws_a_bitmap_and_reports_damaged_files` ("damaged.png: This file is too large to show"), outside the files of this part; vr-media/src/raster/container.rs was being edited at that time. Not run again. All 17 media_reconnect_tests passed (round1/B-test1.log)
- after that run only one doc comment in place_jobs.rs changed; vr-remote/src/fs.rs (part A) and vr-media container.rs were changed by their owners later, not run against here
- `rustfmt --edition 2024 --check` on both files after the last edit: clean
- final green run and clippy: batch gate run by the leader. Own queued run stopped before it started; clippy was never run on this part
- mutations: made only in the copied tree, which is removed. media_reconnect_tests.rs is the same (cmp) as the file written before them, place_jobs.rs differs only in the doc comment of `files_changed`; no "MUT" switch in crates/

## Self-review
- Diff read against findings 1, 3, 4, 5 and the failure cases; no open point beyond "Behaviour to know"

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | two files, each hunk serves finding 1, 3, 4 or 5 |
| BASE-2 | pass | only `take_changed_away` of part A used; no signature outside place_jobs.rs changed |
| BASE-3 | pass | each of the 9 new tests red without its guard, Red proofs |
| BASE-4 | not verified | test output above; final run and clippy: batch gate run by the leader |
| BASE-5 | pass | builds and tests through run-heavy.sh, except the red runs of the built test binary (3 to 30 s each), started directly |
| BASE-6 | pass | comments English, at most 3 lines, no history |
| BASE-9 | pass | answers go only to a media tab of that place and path; no read of a link out without a yes |
| BASE-11, BASE-24 | pass | only git status, diff, show |
| BASE-14, COST-3 | pass | long runs as background tasks, no polling |
| BASE-15 | pass | only the own queued task stopped, with TaskStop |
| BASE-16 | pass | `run_on`, `defer`, `find`, `checked` reused; `look_at` shared by both jobs |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | notes begun before the first change |
| BASE-23 | pass | tests cover both ways back, shown and hidden; the notice test only the automatic way, the only one that names files |
| BASE-25 | not verified | fmt clean; clippy: batch gate run by the leader |
| BASE-32 | pass | D-MP-3 SVG stays a picture; D-MP-9 a hidden tab only gets `load`; D-MP-12, D-MP-13 no code of theirs touched |
| BASE-38 | pass | rustfmt only as a check, on own files |
| BASE-42 | pass | no test setting changed; 30 s only bounds a hang |
| BASE-47 | pass | Readers |
| BASE-51 | pass | mutations never in the shared tree, see Commands |
| BASE-54 | pass | all output in qa-artifacts/FIX-ssh/ |
| BASE-56 | pass | one job function per step; no separate look for the changed list |
| COST-1 | pass | builds through run-heavy.sh, named target dir |
| COST-5 | pass | nothing left running |
| COST-8 | pass | reads batched, one pass per file |
| COST-16 | pass | logs in round1/ |
| COST-26 | pass | only the named test modules and the place audit |
| COST-31 | pass | failure cases written in the handover before the code; self-review above |
| AC-5 | pass | thirty_pictures…: one read, 30 decodes |
| AC-9 | pass | no text path of `recheck_at` changed |
| AC-10 | pass | a_video_changed… green |
| AC-11 | pass | the_last_picture…, a_picture_behind_a_link_out_is_marked… |
| SEC-MP-12 | pass | a_video_changed…: one copy per version |
| SEC-MP-14 | pass | an_svg_that_was_text_before…: read-only, no text |
| USER-21 | pass | only bob@devbox, a.png and the like |
| USER-28 | not verified | fmt run after the last edit; clippy: batch gate run by the leader |

## Gate
- Red in the combined gate on 9e5cc130: remote_file_tests::remote_file_deleted_pictures_are_named_by_the_one_notice_of_a_reconnect, a.png `InSync` instead of `DeletedOnDisk`.
- Cause: the test, not the product, and not a missing wait. It called `files_changed` alone, which since this part starts no job for a media tab. In the product supervisor.rs sends `Reconnected` unconditionally right after `FilesChanged` (lines 627-630), lifecycle.rs then calls `recheck_media_tabs`, and that look sets the marks.
- Change: the test also calls `recheck_media_tabs` after the list, as the reconnect does. Both asserts are unchanged; place_jobs.rs is unchanged.
- `cargo test -p vr-ide --lib --locked -- remote_file_tests media_reconnect_tests remote_lifecycle_tests`: 99 passed, 0 failed (round1/B-gate.log). `rustfmt --check` clean. Clippy not run after this edit.

DONE FIX-ssh-B
