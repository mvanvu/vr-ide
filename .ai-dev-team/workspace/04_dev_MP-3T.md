# MP-3T Tests of the media tab

Status: BLOCKED on the final compile check only. All work is done; the last edit (i18n keys, 12:48) has not been compiled, because the check stops in media_video_tests.rs, a file of another agent. No test has been run (batch mode).

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, SubagentHandback (Agent not used). Skill loaded: `ai-dev-team:implementation`.

## Progress
- 2026-12-22 12:30 first developer: inputs read, media_tests.rs written, never compiled.
- 12:41 second developer: formatted, `mod media_tests;` added to lib.rs, first check: no error, no warning.
- 12:41 to 12:44 the guessed expectations compared with the production code; five corrections (`## Corrections`), formatted again.
- 12:44 second check clean; 12:48 i18n correction; two later checks stopped in another agent's file.

## Next steps
1. Once media_video_tests.rs compiles: the same `cargo check` once. Nothing else is left in this task.
2. The batch gate runs the tests; none has been seen green or red.

## Commands
- `run-heavy.sh cargo check --manifest-path … -p vr-ide --all-targets`, log qa-artifacts/MP-3T/check.log
  - run 1 (12:41, before the corrections): `Finished dev profile [unoptimized] target(s) in 16.07s`, rc=0, no warning
  - run 2 (12:44, after the first four corrections): `Finished dev profile [unoptimized] target(s) in 11.02s`, warnings: 0
  - run 3 (12:48, after the i18n correction): rc=101, only error E0583, lib.rs:95 names `media_video_tests`, file missing; not mine
  - run 4 (the one repeat): rc=101, only error E0432, media_video_tests.rs:19 `use vrcore::...`; not mine. It stops before the types of media_tests.rs are checked
- `rustfmt --edition 2024 crates/vr-ide/src/media_tests.rs`

## Corrections
Each was found by reading the code, not by a run.
- `/trim`, `/upper`, `/indent`: all go through `edit_text` and `editable_doc` in commands/slash.rs, so the user is told why; their flag in `OPS` is now `true`.
- `a_read_the_link_dropped_starts_again_after_the_reconnect`: media.rs now waits `RETRY` after such a read; the test hands `media::tick` a later time instead of waiting.
- `a_deleted_file_keeps_its_picture_...`: counts warnings only; a slow server job may add an info notice.
- `server`: waits for the first folder listing; a late one shares the file's path and would put an open behind it.
- `every_failure_...` and `what_is_no_file_...`: every text key is a literal now; the scan in i18n_tests.rs reads test files too and panics on a variable.

Confirmed as written: the close button is `x` (`CLOSE` in ui/tabs.rs); `/eol`, `/sort`, `/save-as` and typing give the refusal; the replace compares contents (`fingerprint` in vr-search/src/replace.rs), so a file renamed away and back is still replaced; an agreed outside link is remembered for the session (`outside_allowed` in vr-remote/src/fs.rs); a server reads at most 16 MB (`MAX_FILE` in vr-proto/src/limits.rs); a FIFO, socket or folder is refused as no file on both places (vr-fs/src/conformance.rs); the mouse and key order of app.rs `route_mouse` and `handle_key` for the palette, dialogs and the explorer's menu; server rows come from `sync_places` at once, as in `two_places`.

## Failure cases
- a file read without a limit — test media_tests.rs::what_is_no_file_or_too_large_says_so_without_being_read
- a stale answer applied after a change — test media_tests.rs::a_file_changed_while_it_loads_never_shows_the_old_picture, a_file_renamed_while_it_loads_is_read_under_its_new_name
- repeated work on every repaint — test media_tests.rs::an_unchanged_file_is_not_decoded_again, thirty_restored_pictures_decode_only_the_one_shown
- a hidden tab waking the loop — test media_tests.rs::a_hidden_animation_neither_moves_nor_wakes_the_loop
- a failed test leaving a blocked worker — held decoders end when their sender drops (`Held`)

## Tests for the gate
| Test | Proves | Fails when |
|---|---|---|
| no_save_and_no_edit_reaches_the_file_of_a_media_tab | SEC-MP-13, AC-9: 39 save and edit routes, svg and png, both places, file same / changed / changed unseen / deleted: bytes, inode, mtime, decoy, recovery, no question | one route loses its `refuse` or `is` guard |
| a_media_tab_never_holds_up_quitting_and_leaves_no_recovery_file | AC-9 quit and recovery | a media tab counts as modified or enters recovery |
| replace_in_the_project_skips_an_svg_shown_as_a_picture | AC-9 replace | the replace writes the open svg |
| a_picture_that_does_not_open_stays_in_a_running_replace | `open_path` gives the replace claim back | the claim stays after a failed media open |
| a_changed_svg_is_drawn_again_and_never_becomes_text | SEC-MP-14, AC-11: event, reload, late Reload answer, reconnect list | a route reaches `Document::reload` or `apply_fresh` |
| an_unchanged_file_is_not_decoded_again | `Out::Same`, no work on repaint | the version is not compared |
| a_deleted_file_keeps_its_picture_and_is_marked_until_it_is_back | AC-11 | picture dropped, mark lost, notice repeated |
| a_file_changed_while_it_loads_never_shows_the_old_picture | `Job::stale` | the stale answer is applied |
| a_file_renamed_while_it_loads_is_read_under_its_new_name | `same_path`, `renamed` | the old name's answer is applied |
| enter_on_an_explorer_row_..., a_click_on_an_explorer_row_..., the_file_palette_..., a_picture_named_on_the_command_line_opens | AC-1 routes | a route opens the bytes as text or on the wrong place |
| a_missing_local_picture_..., a_missing_server_picture_... | D1 | a tab for a missing local file; no retry |
| an_open_waits_behind_a_job_on_the_same_file | D6 | the tab opens during the job |
| one_path_on_two_places_gives_two_pictures | places kept apart | one tab is taken for the other |
| a_link_out_of_the_servers_folder_is_read_only_after_a_yes | AC-10 outside link: no, again, yes, closed and opened | read before the yes, or asked on repaint |
| thirty_restored_pictures_decode_only_the_one_shown | SEC-MP-3, AC-1 restore | hidden tabs load |
| what_is_no_file_or_too_large_says_so_without_being_read | SEC-MP-1, AC-8, AC-10 | FIFO blocks, size not checked, repaint retries |
| the_real_decoder_draws_a_bitmap_and_reports_damaged_files | AC-8 with the real decoder, no fake | damaged bytes give a picture or no message |
| a_decoder_that_panics_leaves_the_other_tabs_working | SEC-MP-3 | the panic escapes or keeps its turn |
| at_most_two_pictures_are_decoded_at_once | SEC-MP-3 `Gate` | no gate: a third decode begins |
| typing_in_another_tab_goes_on_while_a_picture_loads | AC-8, D3 | decoding on the UI thread |
| a_tab_closed_while_it_loads_cancels_its_worker_... | SEC-MP-3 | no cancel, or the answer is applied |
| a_tab_opened_without_a_link_..., a_picture_stays_while_the_link_is_down_..., a_read_the_link_dropped_... | link down, then back | `load` is not kept |
| the_zoom_keys_..., the_arrows_... | AC-4, D-MP-5, D2 | wrong step, limit or direction |
| keys_that_belong_elsewhere_..., the_mouse_under_a_popup_..., the_wheel_zooms_only_over_the_picture | AC-4 focus: explorer, find box, palette, dialog, explorer menu | the picture takes input that is not its own |
| a_drag_pans_until_the_button_or_the_focus_is_gone | AC-4 | a drag survives release or focus loss |
| an_animation_loops_..., a_hidden_animation_..., a_still_picture_..., a_hidden_tab_reads_its_changed_file_only_when_it_is_shown | AC-5 | wrong wake, hidden work |
| a_terminal_gets_half_blocks_..., transparent_pixels_..., the_window_gets_the_pixels_... | AC-2, AC-3, D-MP-4 | enlarged, not centred, wrong colour depth, drawn over another tab |
| every_failure_is_one_plain_line_in_the_tab, a_cut_animation_... | AC-3, AC-8 | no or raw message |
| control_and_direction_characters_..., a_link_targets_control_characters_... | SEC-MP-15 | a raw name on the screen or in a notice |
| tabs_are_hit_where_they_are_drawn_whatever_the_name_holds | tab hit areas and close button | measured from another name than drawn |
| a_tiny_window_draws_without_a_panic | small areas | arithmetic underflow |

## Not covered
- The claim release in `commands/search.rs::open_result`: it needs a server tab on the same path before a local result is opened; the function is private and no test here reaches it.
- Popups, menus and borders over the window's pixels (AC-2): drawn by window_frontend.rs, only `placed` is checked here.
- Written by the fixing agent: retry with a faked answer, permission text, mouse release after a selection, quiet recheck, replace reason for an SVG, go to line and find box on a picture, open from search results. `a_read_the_link_dropped_...` stays: it is the only one with a real broken link.

## Hook gaps
- `preview`, `confirm` and `result` of search_tests.rs and `wait_index` of explorer_tests.rs are private; short own versions are in media_tests.rs.

## Defects found in production code
None new. The one noted earlier (media.rs `apply`, a read that failed as not connected was never tried again when its answer came after the reconnect) is fixed in the current media.rs (`Tab::retry_at`). Read in the code; no test was run.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| app for a test | app_tests.rs | reused `test_app`, `press`, `run` |
| keys, notices, slash commands | slash_tests.rs | reused `key`, `typ`, `notices`, `set_input_and_enter` |
| two places on one path | explorer_tests.rs | reused `two_places`; it hides the link handle, so `server` here is built the same way and keeps it |
| server | vr_remote::testkit | reused `remote_at`, `cut`, `kill` |
| search waits | search_tests.rs | reused `wait_search` |
| decoder, waits | media::testing | reused all but `set_budget` (covered in media.rs) |
| folder snapshot | remote_explorer_tests.rs `snapshot` | own `snap`: it needs inode and mtime |

## Self-review
- media_tests.rs was read in full against media.rs, media_view.rs and the called parts of app.rs, place_jobs.rs, commands/{file,slash,search,find,explorer,explorer_menu,app}.rs and ui/tabs.rs.
- No sleep decides a result: sleeps only pace bounded waits, animation time is passed in, decoders are held on channels.
- `at_most_two_pictures_are_decoded_at_once`: "no third decode began" can only miss a fault, never fail wrongly; the counted maximum at the end is the firm check.
- No test was removed: none was found to repeat another.
- Not done: a compile of the i18n correction, and any run of the tests.

## Files
- crates/vr-ide/src/media_tests.rs (new)
- crates/vr-ide/src/lib.rs (`mod media_tests;` and its `#[cfg(test)]`)

unverified: tree not compiled since the i18n correction in media_tests.rs (12:48)

## Rule compliance
`pass` on an AC or SEC row means: the test exists, compiles and was compared with the code. None has run.

| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `## Files` |
| BASE-3 | pass | `## Tests for the gate`, column "Fails when"; no red run in batch mode |
| BASE-4 | pass | `## Commands`, qa-artifacts/MP-3T/check.log |
| BASE-5 | pass | every check through run-heavy.sh |
| BASE-6 | pass | comments in crates/vr-ide/src/media_tests.rs |
| BASE-14 | pass | every check as background tasks, no wait loop |
| BASE-16 | pass | `## Reuse` |
| BASE-19 | pass | `## Progress` |
| BASE-27 | pass | `local`, `server`, `session_window` in media_tests.rs: temp folders and an in-process server |
| BASE-32 | pass | D-MP-1, 3, 4, 5, 9 and D1 to D7 are what the tests expect |
| BASE-38 | pass | rustfmt named media_tests.rs only |
| BASE-54 | pass | CARGO_TARGET_DIR qa-artifacts/MP-3T/target-dev |
| BASE-56 | pass | no production code; helpers used by several tests |
| COST-1 | pass | run-heavy.sh for each check |
| COST-3 | pass | no polling |
| COST-5 | pass | nothing left running |
| COST-8 | pass | corrections made in one pass |
| COST-16 | pass | output to check.log only |
| COST-31 | pass | `## Failure cases`, `## Self-review` |
| COST-37 | pass | sccache, CARGO_INCREMENTAL=0 |
| COST-38 | pass | only `check` was run |
| COST-39 | pass | `Held` lets every decoder end; the server handle ends with its test |
| AC-1 | pass | explorer, palette, command line and restore tests |
| AC-2 | pass | a_terminal_gets_half_blocks_in_the_themes_colour_depth, the_window_gets_the_pixels_over_blank_cells_only_while_the_tab_is_shown |
| AC-3 | pass | every_failure_is_one_plain_line_in_the_tab, a_cut_animation_says_that_only_its_first_frame_is_shown |
| AC-4 | pass | the_zoom_keys_step_between_their_limits_and_zero_fits, a_drag_pans_until_the_button_or_the_focus_is_gone |
| AC-5 | pass | an_animation_loops_and_wakes_the_loop_for_its_next_frame, a_hidden_animation_neither_moves_nor_wakes_the_loop |
| AC-8 | pass | the_real_decoder_draws_a_bitmap_and_reports_damaged_files |
| AC-9 | pass | no_save_and_no_edit_reaches_the_file_of_a_media_tab |
| AC-10 | pass | a_link_out_of_the_servers_folder_is_read_only_after_a_yes |
| AC-11 | pass | a_deleted_file_keeps_its_picture_and_is_marked_until_it_is_back |
| SEC-1 | pass | what_is_no_file_or_too_large_says_so_without_being_read |
| SEC-3 | pass | at_most_two_pictures_are_decoded_at_once, a_decoder_that_panics_leaves_the_other_tabs_working |
| SEC-13 | pass | no_save_and_no_edit_reaches_the_file_of_a_media_tab |
| SEC-14 | pass | a_changed_svg_is_drawn_again_and_never_becomes_text |
| SEC-15 | pass | control_and_direction_characters_of_a_name_never_reach_the_screen |

n-a: BASE-2, BASE-9, BASE-23, BASE-47, BASE-53 (no production code, contract or stored value changed)
n-a: BASE-7, BASE-11, BASE-12, BASE-13, BASE-24, BASE-31 (no commit, index change, other repository, deletion or container)
n-a: BASE-8, BASE-17, BASE-28 (no dependency, install or third-party change)
n-a: BASE-10, COST-4, COST-9 (merged into other rules)
n-a: BASE-15, BASE-18 (no task stopped, no agent started)
n-a: BASE-20, BASE-26 (nothing removed or rewritten)
n-a: BASE-21, BASE-22, BASE-29, BASE-30, BASE-33, BASE-40, BASE-41, BASE-43, BASE-44, BASE-48 (no secret, new name, shared data, browser, outside system or account)
n-a: BASE-25, BASE-37, BASE-46, COST-10, COST-15, COST-26 (batch mode: guard, snapshots, runs and runtime evidence come at the gate)
n-a: BASE-34 (no step blocked by a permission)
n-a: BASE-35, BASE-36, BASE-45, BASE-50, BASE-52 (leader's or verifier's)
n-a: BASE-39, BASE-42, BASE-49, BASE-51, BASE-55 (no schema, test setting, probed program, experiment on a project file or e2e)
n-a: COST-2, COST-6, COST-7, COST-11, COST-13, COST-17, COST-18, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-28, COST-30 (no test run, audit, browser, script, image or qc work)
n-a: COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader's)

DONE MP-3T (its last edit compiled in the clean vr-ide --all-targets check of 13:02, qa-artifacts/MP-4B/check.log)
