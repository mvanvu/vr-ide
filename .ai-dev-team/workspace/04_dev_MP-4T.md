# MP-4T Tests of SVG as text / as picture

Status: complete, compile check clean, not run (batch mode).

## Progress
- 13:17 started: brief, MP-4C notes and the reviews of the media tests read.
- 13:23 production code, helpers and existing test idioms read; first message (three review findings) worked in.
- later: messages 2 (label ignored for 400 ms after an open) and 3 (SSH "Open as Picture" is a place job) worked in; each message cancelled the write of the test file, so it reached the disk only at the context limit (258k).
- test file written, mod line in lib.rs, rustfmt run.
- 13:32 second developer: first compile check queued; whole test file, place_jobs.rs and the notes of MP-4C read.
- 13:33 cases added for the switch's own server read (`server_window`, `Link`): typed, deleted, closed, moved, link lost.
- 13:38 first check clean; "## Fix round 2" of MP-4C read, its table turned into tests; last edit of the test file 13:40.
- 13:40 self-review of the whole file against the round 2 code; second check queued on the final file.
- 13:43 second check clean, notes checked.

## Done
- `crates/vr-ide/src/media_svg_tests.rs` (new) and its `#[cfg(test)] mod media_svg_tests;` in `lib.rs`.

## Check against the fixes
- `a_switch_to_the_picture_without_a_connection_leaves_the_text`: expects exactly one notice, asked directly and from the queue, and the same document id; after the reconnect a deleted file still keeps the text.
- `the_last_copy_of_a_deleted_file_is_never_given_up_for_the_picture`: also the deletion nobody reported, LOCAL and SSH; any message is accepted.
- `a_switch_to_the_picture_that_waited_looks_at_the_tab_again`: expects "has unsaved changes" and `media.gone` after the wait. The read itself: `a_switch_whose_read_runs_looks_at_the_tab_again`.
- `the_text_in_place_of_a_picture_is_the_newest_recent_file`, `a_command_for_the_form_a_tab_already_has_changes_nothing`: the two minor findings.
- `mouse()` in the test file passes a time one second ahead to `App::handle_mouse_at`, so no press counts as the end of a double click. I did not read the new guard in media.rs beyond `now - opened <= DOUBLE_CLICK`.

## Reuse
| Needed | Used |
|---|---|
| window and SSH place on one path string | `explorer_tests::two_places` |
| keys, notices, palette titles | `slash_tests::{key, typ, notices, titles}`, `app_tests::run` |
| fake decoder, cover, player | `media::testing::*` |
| queue behind a busy file | `place_jobs::hold`, `pending` |
| files of a folder with bytes | `remote_explorer_tests::snapshot` |
| search wait | `search_tests::wait_search` |
| own short versions (private elsewhere) | `quiet`, `show`, `by_len`, `listed_row`, `session_window` (media_tests.rs), fake grid (links_tests.rs) |
| hold a server's answer | `vr_remote::testkit::remote_at`, `ServerHandle::{cut, heal, kill}` as remote_file_tests.rs; the handle of `two_places` is private, so `server_window` puts its own connection in the place |

## Failure cases
Tests written for each case of 04_dev_MP-4C.md, LOCAL and SSH unless the code has only one: overlap of a busy file with a switch to text, out-of-folder link, disk check around a switch and late search result are SSH; terminal link, session, recent files and label-only are LOCAL.

## Tests for the gate
Expected to pass with the fixes; nothing was run. Test: what makes it fail.
- `every_way_to_the_text_keeps_the_tab_and_the_files_and_the_text_can_be_saved`: a new tab, a moved tab, a written file, a save on the other place, for menu, palette, label.
- `the_text_becomes_a_picture_in_the_same_tab_and_nothing_is_written`: a second tab or a write.
- `a_switch_acts_only_on_the_tab_of_its_place`: a tab looked up by path only.
- `a_switch_to_a_file_that_is_gone_...`, `a_switch_to_the_text_without_a_connection_...`: the picture dropped before the text is read, or two messages.
- `opens_of_one_svg_that_wait_together_...`, `a_switch_asked_twice_...`: no second look for the tab after a wait.
- `opening_an_svg_again_never_replaces_unsaved_text`, `unsaved_text_is_never_given_up_...`: the unsaved check lost.
- `a_pictures_late_answer_...`, `a_late_answer_for_the_first_picture_...`: answers matched by path instead of document id. The decoder is held; its end is known when the worker dropped it.
- `a_check_of_the_file_around_a_switch_never_mixes_the_two_forms`: a check's text put in a picture tab, in both orders and both directions.
- `changes_on_disk_and_a_reload_keep_the_text_form`, `unsaved_svg_text_is_recovered_like_any_other_text`: a route that asks for the file name instead of the view.
- `a_search_result_in_an_svg_...`, `a_late_search_result_over_a_servers_picture_...`, `a_local_search_result_leaves_the_servers_picture_...`: a result that shows the picture; `editor_mark` holding the picture tab; the first tab on the path taken.
- `a_terminal_link_with_a_line_...`: the line not leading to the text, or a link without a line leading there.
- `a_link_out_of_the_servers_folder_...`: the text opened without a question, or as a picture after the yes.
- `a_new_svg_file_opens_as_text_...`: a picture for an empty file, or the file made on both places.
- `the_palette_offers_...`, `the_menu_offers_...`, `the_menu_opens_no_other_row_...`: the offer or the row check lost.
- `the_label_works_in_every_state_...`, `only_the_label_of_an_svg_opens_the_text`: label cut at 24 columns, a pan begun by the press, a label on a PNG or video.
- `the_find_box_searches_the_text_a_switch_read_again`: `forget_matches` lost (no frame between the two switches).
- `a_pan_ends_with_the_button_...`: `drag` left set, or text selected.
- `a_session_brings_an_svg_back_in_the_form_it_had`: `as_text` lost or written for another tab, or an old file refused.
- `a_restored_video_starts_no_player_until_it_is_asked_for`: restore or a frame calls `play`; Enter then shows that the fake is reached.
- `a_switch_whose_read_runs_looks_at_the_tab_again` (SSH): the text given up after typing, a deletion or a lost link; a closed tab coming back; more or less than one message.
- `text_asked_for_while_the_switch_reads_is_not_covered_by_the_picture` (SSH; search result, "Open as Text", command): `keep_text` lost.
- `the_picture_chosen_again_while_the_text_is_read_stays` (SSH): the `picture_ask` check in `finish_open` lost.
- `a_late_picture_leaves_the_tab_the_user_went_to` (SSH): `replace_doc` making its tab active; two asks blocking each other.
- `a_save_asked_while_the_switch_reads_is_done_before_the_picture`, `save_as_and_the_picture_asked_together_are_both_done`, `a_replace_question_between_the_two_is_answered_before_the_picture` (SSH, both orders): `later_waits` or `target_keys` lost, the file is then never written; also `.txt` as the new name, Replace and Cancel.
- `an_svg_too_large_for_a_picture_keeps_its_text` (LOCAL and SSH): the limit off by one in either direction, the size asked with the image limit.

## Not covered
- Explorer click or Enter on an SVG already open as text (same route as `open` in the tests).
- An SSH terminal's path link: it never opens a file, tested in links_tests.rs.
- The double click on the label: in media_video_tests.rs.
- Release after a text selection when the text became a picture: tested in media.rs.

## Production defects
None found.

## Self-review
The whole final file was read once against the code of round 2.
- Red for its own reason: each test above names its guard. The overlap tests assert first that the job waits (`pending`, the "waiting for the server" notice), so they cannot pass because nothing overlapped.
- Expected values traced: notices in en.toml (`media.svg_unsaved`, `media.gone`, `media.too_large`, `media.svg_only`, `rfile.waiting`), selections from SVG, picture width from the byte count.
- Time: a cut link never answers, so a held read is held on every machine. `PATIENCE` only bounds a wait that never ends; `mouse()` hands in its own time.
- Found and fixed while reading: a padding width above the limit of `format!` (would panic), now `repeat`; a comment that was wrong after round 2.
- If a test is red, look first at: the menu on SSH needs the listing event; `titles()[0]` in the palette case; the count of three waiting steps in the check test.

## Commands
- `rustfmt --edition 2024` on the test file only.
- `run-heavy.sh cargo check --manifest-path .../Cargo.toml -p vr-ide --all-targets --target-dir .../MP-4C/target-dev`, log `qa-artifacts/MP-4T/check.log`; run 1 exit 0; run 2 on the final file:
```
    Checking vr-ide v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 18.55s
exit 0
```
- No build, test or clippy (batch mode). Nothing left running.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-14 | pass | `## Tests for the gate`: menu, palette, label, search, links, session; compiled, not run (batch mode) |
| SEC-14 | pass | SEC-MP-14: `unsaved_text_is_never_given_up_for_the_picture`, `changes_on_disk_and_a_reload_keep_the_text_form`, `opens_of_one_svg_that_wait_together_end_in_one_text_tab`; compiled, not run |
| USER-21 "tests and test data never name the user's other projects, customers, hosts, accounts or company; neutral placeholders." | pass | media_svg_tests.rs uses a.svg, copy.svg, n.txt, bob@devbox only |
| BASE-1 | pass | media_svg_tests.rs and its mod line, lib.rs:93 |
| BASE-3 | pass | this task is the tests; none was seen failing, no run is allowed in batch mode; what turns each red is in `## Tests for the gate` |
| BASE-4 | pass | `## Commands` |
| BASE-5 | pass | `## Commands`: both checks through `run-heavy.sh` |
| BASE-6 | pass | media_svg_tests.rs: English, no history or task IDs, at most 3 lines apart from the file header |
| BASE-11 | pass | only `git status` and `git diff` were run |
| BASE-14 | pass | both checks were background tasks, the turn ended while they ran |
| BASE-16 | pass | `## Reuse` |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | `## Progress` |
| BASE-23 | pass | `both()` in media_svg_tests.rs runs LOCAL and SSH; cases with one place only are named in `## Failure cases` and `## Tests for the gate` |
| BASE-24 | pass | no index or history command |
| BASE-27 | pass | temp folders, fake decoder, cover and player, in-process server (`window`, `server_window`) |
| BASE-32 | pass | D-MP-3: `the_text_becomes_a_picture_in_the_same_tab_and_nothing_is_written`; D-MP-12: `the_last_copy_of_a_deleted_file_is_never_given_up_for_the_picture`, `a_session_brings_an_svg_back_in_the_form_it_had` |
| BASE-38 | pass | rustfmt on media_svg_tests.rs only |
| BASE-42 | pass | every wait ends on its event; `PATIENCE` is only the bound of a hang |
| BASE-54 | pass | log in `qa-artifacts/MP-4T/`; target dir as the brief gives it |
| BASE-56 | pass | two helpers for the held link (`server_window`, `Link`), used by 7 tests |
| COST-1 | pass | `## Commands` |
| COST-2 | pass | no test, build or clippy run |
| COST-3 | pass | no polling of the checks |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched reads, one pass per edit |
| COST-16 | pass | `qa-artifacts/MP-4T/check.log` |
| COST-31 | pass | `## Failure cases`, `## Self-review` |
| COST-37 | pass | `RUSTC_WRAPPER=sccache`, warm target dir of MP-4C |
| COST-38 | pass | check 2 ran after the last edit; `## Tests for the gate` |
| COST-39 | pass | `Link`, `Held` and `quit` end the server, decoder and terminal of each test; not seen in a run |

n-a: BASE-2, BASE-9, BASE-20, BASE-47 (no production code changed) · BASE-7 (no commit) · BASE-8 (no dependency change) · BASE-10 (merged into COST-26) · BASE-12, BASE-13 (nothing outside the repo, nothing deleted) · BASE-15 (no process stopped) · BASE-17, BASE-22 (no toolchain change, no config name) · BASE-21 (no secrets)
n-a: BASE-25 (batch mode: the brief forbids clippy, the guard runs at the gate) · BASE-26, BASE-28, BASE-36, BASE-39 (no rewrite, third-party code, app scope or schema) · BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-41, BASE-43 (no browser, shared app, container, other system or access rule) · BASE-34 (no step blocked) · BASE-35, BASE-45, BASE-52 (leader records)
n-a: BASE-37, BASE-46, BASE-48, BASE-49 (no runtime defect, runtime evidence, machine state or probed program) · BASE-44, BASE-53, BASE-55 (no fake backend, stored server value or web screen) · BASE-50 (verifier rule) · BASE-51 (no experiment on a project file)
n-a: COST-4, COST-9 (merged) · COST-6, COST-7, COST-13 (no audit, page read or script kept) · COST-10, COST-11, COST-15, COST-18, COST-26, COST-28 (no test run in batch mode, no goldens)
n-a: COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules) · COST-17, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-30 (no images, sweep, re-check, long run, load or review)

DONE MP-4T
