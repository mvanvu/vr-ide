# Review MP-4T (commit c1f694b4)

Static review: nothing built or run (batch mode). The working tree has uncommitted changes in app.rs, media.rs and media_video_tests.rs; line numbers of product files are from the working tree.
Counts: 0 blocker, 0 major, 3 minor. Test paths are crates/vr-ide/src/media_svg_tests.rs unless noted.

## Findings

[minor] media_svg_tests.rs:675 — `a_switch_asked_twice_...` does not prove the second ask happened
Scenario: the label press is ignored (moved label, stale `text_at`, double-click guard) -> only the key asked, one text tab, test green.
Fix: after the click assert `place_jobs::pending(&fx.t.app) == 3` (hold, first ask, second ask).

[minor] media_svg_tests.rs:994 — the reverse order (Save As check running, then picture) depends on reply order to go red
Scenario: `picture_first == false` in `save_as_and_the_picture_...` and `a_replace_question_...` with the tab's own path removed from `target_keys` (place_jobs.rs:1427): the picture read and the check run side by side; if the check's answer is applied first, the save starts first and the iteration passes. The `picture_first == true` iteration, run first, still fails, so the tests as a whole catch the removal.
Fix: in `picture_and_save_as` assert that the second request was queued (notices contain "waits for the earlier server call"); without the guard it says "waiting for the server".

[minor] media_svg_tests.rs:249-294, 385, 1619 — private helpers of media_tests.rs written again (BASE-16)
Scenario: `quiet`, `draw_in`, `draw`, `show`, `screen`, `by_len`, `listed_row`, `session_window` exist in media_tests.rs:238-285, 783, 983 -> two copies to keep in step.
Fix: make them `pub(crate)` in media_tests.rs and import them.

## Answers
1. Red without the guard: yes, traced for the guards of the round findings: `later_waits` (:972, save typed before the picture), `keep_text` at its three routes (:913), `picture_ask` in `finish_open` place_jobs.rs:842 (:942), SVG limit at the read and in `show_picture` (:1067), second look `only_copy` and `NotFound` arm (:853), find-box `forget_matches` (LOCAL half of :1566; the key is tab index, path, version, length, find.rs:123), menu row check explorer_menu.rs:306 (:1460).
   Exceptions: the first two findings. Also, where two layers give the same outcome, removing one stays green (no test defect to fix): the `connected` guard place_jobs.rs:700 (fs is gone, `place_gone` gives the same message, so :573 passes without it); search.rs:1294 `own_first` versus the LOCAL filter of `App::open_form` app.rs:935 (:1263); `svg_picture` at media.rs:1618 versus the per-frame reset of `text_at` (:1534). The deleted branch of `only_copy` is not isolated by :732 but is by the `Deleted` case of :763.
2. Expected values: no wrong one found. Notice texts match en.toml:748, 768, 786, 787; picture width is the byte count (`by_len`, info "W × H · TEST", media.rs:1510-1522); tab order and places in :509 and :1263 follow `find(place, path)`; link position (1, 9) is line 2, column 10; Replace/Cancel file contents and tab names in :1036 follow button 0 = Replace; recovery copies are flat files in `recovery_dir`.
3. No result depends on a short real time: held reads use a cut link, held decodes a channel, `mouse()` passes now + 1 s, `PATIENCE` only bounds a hang. No real home folder (temp folders, `recovery_dir` set, `Keymap::load(None)`), no network (in-process server), no real decoder, cover or player; `/bin/sh` is only set as the shell and no test starts one. No shared static or environment change, so no order dependence. The only timing sensitivity is the second finding.
4. AC-14, SEC-MP-14, round 0 and round 1 findings: each has a test (reload and disk change on a picture tab is media_tests.rs:646; Go to Line over a picture is dialog_tests.rs:149). D-MP-12 "local files only": the session test is LOCAL only, no assertion on a server SVG tab (low).
   "Not covered": explorer click/Enter on an SVG open as text, low (explorer.rs:1912 `open_at_then`, :1944 `open_path`, both driven at :690); SSH terminal path link, none (never opens a file); double click on the label, none (media_video_tests.rs:527 exists); release after a text selection, none (media.rs:1929 exists).

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/media_svg_tests.rs | read |
| crates/vr-ide/src/lib.rs | read |

## Rule check MP-4T
| ID | Result | Evidence |
|---|---|---|
| BASE-1 | pass | commit holds the test file and the mod line in lib.rs |
| BASE-3 | pass | answer 1; two tests are weaker in one respect (minor) |
| BASE-6 | pass | English, no history or task IDs; item comments at most 3 lines; the file header :1-7 is two 3-line paragraphs |
| BASE-16 | fail | minor: helpers of media_tests.rs written again, third finding |
| BASE-23 | pass | menu, palette, label :447; search :1230; link with a line :1313; New File :1361; session :1651 |
| BASE-27 | pass | temp folders, `recovery_dir` set in `window` (:70), session state in a temp folder :1642 |
| BASE-32 | pass | D-MP-3 :491, D-MP-12 :732 and :1651, Go to Line in dialog_tests.rs:149 |
| BASE-42 | pass | answer 3 |
| BASE-56 | pass | `Fx`, `Held`, `Link` each used by several tests |
| AC-14 | pass | BASE-23 row; restore keeps the form :1651 |
| SEC-MP-14 | pass | refused on modified text :711, one tab :647, disks unchanged :491; picture reload media_tests.rs:646 |
| USER-21 | pass | only a.svg, n.txt, bob@devbox placeholders |

APPROVED MP-4T
