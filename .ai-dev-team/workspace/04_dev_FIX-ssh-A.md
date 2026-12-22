# FIX-ssh part A, round 1: the client's file system (fs.rs)

unverified: fs.rs not compiled since the last edit of its tests (16:00, `on_place` and `Place.replaced`); the product code in it did not change after the build of 15:37. The leader's combined clippy and test run covers both.

## Progress
- 15:30 start: brief, handover, findings 2, 4, 6 and fs.rs read; failure cases below written before the code
- 15:31 code written (contract function first), then the tests
- 15:37 test run: 17 of 19 green, 2 hung (see below); stopped
- 16:00 tests bounded, the cause removed; second run stopped in the queue on the leader's word, it had not started
- 16:01 rustfmt check clean; no edit after it

- Files changed: crates/vr-remote/src/fs.rs
- Tests added: 6, in the same file (list under Failure cases)
- Deviations: no red proof was run in this part, see Red proofs
- Out of scope: `Remote::replace_session` can hang when the replaced session is still up; no product path does that today

## Findings
- 2 fixed: `changed_docs` (fs.rs:895) compares text tokens only and leaves out every path read as a picture or video, so none is hashed before the held saves and `Reconnected`. The versions are kept for at most 4096 files (`use_viewed`, :304); the one unused longest goes.
- The change is still told: `seen` (:1303) followed by `take_changed_away` (:127). `Viewed::note` (:289) keeps the version of the link before, so a newer read by the shown tab does not hide it, and ignores an answer of an older link.
- 4 fixed for this side: `open_root` (:724) remembers a folder answered with NotFound or NotDir; `read_media` (:1316) of a path below it, in no open folder, fails with NotFound. `seen`, `hash` and saves stay as they were.
- 6 fixed: `read_media` makes the entry before the read and notes only into an entry that is still there; `set_token` (:473) removes it.

## The run that hung (15:37)
Only the two tests hung, not the new product code. Found by reading; no stack was taken.
- remote.rs:313 `replace_session` overwrites `link.session` while it holds the `link` lock. If that was the last handle of a session still `Connected`, its drop (session.rs:661) runs `Shared::end` (session.rs:402), whose watcher calls `set_state` (remote.rs:336), which waits for `link` on the same thread.
- The test helper `reconnect()` replaced a session that was still up and kept no handle. The third test that uses it passed because its held read kept one.
- The window cannot get there: the supervisor starts a cycle only when the link is Stalled or Failed (supervisor.rs:466, 474, 481), which is after the session ended, and `end` returns at once for an ended session (session.rs:405).
- fs.rs holds `media`, `docs`, `lost`, `roots` and `gone_roots` each for one statement or block, never two at once and never across a request.
- Fix, tests only: `Place.replaced` keeps the replaced session; the five tests that talk to a helper run in `on_place` (:1769), which fails with a message after 60 s, so every wait inside has an end.

## Failure cases
- versions kept without end: test fs.rs::fs_viewed_versions_are_capped_and_the_longest_unused_goes
- a picture read ends after the file became text: test fs.rs::fs_a_picture_read_that_ends_after_the_file_became_text_notes_no_version
- a picture is hashed before `Reconnected`: test fs.rs::fs_a_picture_that_was_text_is_not_asked_for_before_the_saves
- the change is lost because the shown tab read the new version first: test fs.rs::fs_a_change_while_the_link_was_lost_is_told_also_after_a_newer_read
- an answer of an older link noted over a newer one: test fs.rs::fs_an_answer_of_an_older_link_does_not_replace_a_newer_version
- the folder is gone, is a file now, or comes back: test fs.rs::fs_a_picture_below_a_folder_found_gone_is_not_found
- a hung or cut link: n-a, no new request; the calls keep their deadlines

## Red proofs
Run by part B on a copy of the tree, through the vr-ide tests (logs in qa-artifacts/FIX-ssh/round1/):
- `before` forgotten at a newer read (B-red-forget-before.log): a_change_the_shown_tab_read_before_the_look_is_still_named FAILED
- pictures hashed in `changed_docs` (B-red-hash-pictures.log): the_reconnect_asks_for_no_picture_and_the_look_for_no_closed_one FAILED

Not run, for all six tests of fs.rs:
- fs_viewed_versions_are_capped_and_the_longest_unused_goes: without the removal in `use_viewed`
- fs_a_picture_read_that_ends_after_the_file_became_text_notes_no_version: `use_viewed` after the read
- fs_a_picture_that_was_text_is_not_asked_for_before_the_saves: without the `retain` in `changed_docs`
- fs_a_change_while_the_link_was_lost_is_told_also_after_a_newer_read: `before` cleared in `note`
- fs_an_answer_of_an_older_link_does_not_replace_a_newer_version: without the `g > generation` arm
- fs_a_picture_below_a_folder_found_gone_is_not_found: without the check in `read_media`

No mutation was ever made in the project's fs.rs, so there is nothing to undo.

## Red proofs, run on a copy of 9e5cc130
All six green without a change; each FAILED with its guard off (logs and mutation diffs in qa-artifacts/FIX-ssh/redproof-logs/). The copy is deleted. This replaces "Not run" above.

| Test (fs_...) | Guard switched off | Result without it |
|---|---|---|
| viewed_versions_are_capped | cap in `use_viewed` | red, fs.rs:1746, 4097 != 4096 |
| a_picture_read_that_ends_after_the_file_became_text | `use_viewed` moved after the read | red, fs.rs:1958, [] != [a.svg] |
| a_picture_that_was_text | `retain` in `changed_docs` | red, fs.rs:1927, a.svg asked for |
| a_change_while_the_link_was_lost | `before` cleared at a same-link read | red, fs.rs:1902, read.png not told |
| an_answer_of_an_older_link | `g > generation` arm | red, fs.rs:1944 |
| a_picture_below_a_folder_found_gone | `in_gone_root` check in `read_media` | red, fs.rs:1976, PermissionDenied != NotFound |

## New states (round 1)
- `gone_roots`: a folder leaves it when it opens again; an open folder always wins (`in_gone_root` asks `root_of` first). One entry per folder that failed to open.
- `Viewed.before`: replaced at the first answer of each newer link; moves with a rename; dropped when the file becomes text.

## Commands
```
15:37 cargo test -p vr-remote --lib --locked -- fs   (round1/A-green1.log)
  19 tests: 17 ok, 2 "running for over 60 seconds", stopped:
  fs_a_change_while_the_link_was_lost_is_told_also_after_a_newer_read
  fs_a_picture_that_was_text_is_not_asked_for_before_the_saves
16:01 rustfmt --edition 2024 --check crates/vr-remote/src/fs.rs: exit 0
not run: the tests after the fix of the hang, clippy
```

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| tell the caller something beside the trait's answer | fs.rs | pattern of `take_listed` |
| hold a request, a helper in the test | fs.rs tests, testkit.rs | `set_locate_hook`, `remote_at` reused; `Place` is new, private to the tests |

## Readers
- `sh.media`: written by `read_media`, `seen`, `set_token` (removes), `move_docs`; read by `seen` and `changed_docs`. No save reads it.
- `sh.docs`, the version a save expects: writers unchanged; `read_media` and `seen` do not write it.
- `changed_docs`: only supervisor.rs:619.

## Self-review
- A touched file with the same bytes counts as changed, as the text list does.
- Two drops in a row without a look between them: compared with the version of the last link, so a change read by the tab in between is not named again.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only crates/vr-remote/src/fs.rs changed |
| BASE-2 | pass | no trait or wire change; one new public function, the contract with part B |
| BASE-3 | fail | the six red proofs are listed, not run, on the leader's word |
| BASE-4 | fail | two of six tests have not been seen green; the combined run decides |
| BASE-6 | pass | accepted by the edit guard |
| BASE-14 | pass | runs as background tasks |
| BASE-15 | pass | only own tasks stopped, with TaskStop |
| BASE-16 | pass | Reuse table |
| BASE-19 | pass | notes begun 15:30, before the first change |
| BASE-24 | pass | only git status, diff, show |
| BASE-25 | fail | clippy not run, left to the combined run; rustfmt check exit 0 |
| BASE-38 | pass | rustfmt on fs.rs only |
| BASE-42 | pass | fs.rs:1769 `on_place`, 60 s bounds a hang only |
| BASE-47 | pass | Readers section |
| BASE-51 | pass | no mutation made in the project tree |
| BASE-54 | pass | logs in qa-artifacts/FIX-ssh/round1/ |
| BASE-56 | pass | one struct, one set, no option |
| COST-1 | pass | runs through run-heavy.sh |
| COST-5 | pass | both background tasks stopped, nothing left running |
| COST-26 | pass | only the `fs` filter |
| COST-31 | pass | Failure cases before the code, Self-review |
| AC-10 | pass | `read_media` still returns the bytes and version read; B-red-none.log has the video test green |
| AC-11 | pass | fs_a_picture_below_a_folder_found_gone_is_not_found ok in A-green1.log |
| SEC-MP-12 | n-a | no copy of a video is made here |
| SEC-MP-14 | pass | no text version written by `read_media` or `seen` |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | only a.png, b.txt and the like |
| USER-28 "developers run check after their last edit" | fail | rustfmt only; clippy left to the combined run on the leader's word |

n-a: the other BASE and COST items (no commit, install, browser, UI, CI setting or sub-agent in this part)

DONE FIX-ssh-A
