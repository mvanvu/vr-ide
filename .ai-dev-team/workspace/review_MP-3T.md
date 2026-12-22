CHANGES_REQUESTED MP-3T (round 0)

Scope: commit 5dbe63c8; production code read at 8197096f. Nothing was built or run. Counts: 0 blocker, 1 major, 3 minor.
Skills loaded: ai-dev-team:code-review-checklist.

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/media_tests.rs | read |
| crates/vr-ide/src/lib.rs | read |
| .ai-dev-team/workspace/04_dev_MP-3T.md | read |

## Findings

[major] crates/vr-ide/src/media_tests.rs:1628 — the link-question test cannot fail (SEC-MP-15)
Scenario: remove `sanitize` from `ask_outside` (place_jobs.rs:686) and the test still passes. The dialog draws its text with `Buffer::set_stringn`, which drops control characters (ESC) and zero-width ones (U+202E), so the buffer never holds an unsafe character; this route adds no notice. `safe_screen` is the only assertion besides `dialog.is_some()`.
Fix: assert the cleaned text positively, e.g. the screen (or the dialog's message) contains `o^[[2J<U+202E>ut.png`; use a short enough target so the line does not wrap inside it.
Related: in `control_and_direction_characters_...` (:1613) the screen half is weak for the same reason; the notices half does catch a lost `sanitize` in `media::name`. A positive `<U+202E>` assertion would cover the tab label too.

[minor] crates/vr-ide/src/media_tests.rs:703 — the server case of the explorer test depends on machine load (BASE-42)
Scenario: a server folder listing that takes longer than `fs_cache::LIST_WAIT` (300 ms) returns `WouldBlock`, the row is not there and `expect("the picture's row")` panics. `quiet` in `server` (:110) does not wait for it: listings are not place jobs, so `pending` is 0 at once. The note in `## Corrections` that `server` waits for the first listing is therefore not what the code does.
Fix: before looking for the row, run `app.tick` until it appears, bounded by `PATIENCE`.

[minor] crates/vr-ide/src/media_tests.rs:366 — save and edit routes the OPS table misses (SEC-MP-13)
Routes counted in production and absent: `find.replace_one`, `find.replace_all`, `find.replace_open` and the late `find::answer_replace` (file-scope replace); Replace in Project over SSH (the replace test at :528 is local only). `edit.outdent`, `edit.move_line_down`, `/unique`, `/lower` share the `editable_doc` gate that other rows exercise. All end in `editable_doc` or a refusal by reading, so no defect is known.
Also: `edit.paste` (:424) runs with an empty clipboard, so it does nothing with or without a guard.
Fix: add the four find rows with a non-empty find and replace input; set the clipboard before the loop.

[minor] crates/vr-ide/src/media_tests.rs:718 — "the tab shows its name" is not proven
Scenario: the explorer is visible in this test, so `photo.png` is on the screen with no tab name at all.
Fix: assert on the tab strip row (`app.layout.tabs.y`).

## Notes, not findings
- `typing_in_another_tab_...` (:1076): if decoding moved to the UI thread, `draw` would block on the held channel and the test would hang instead of failing.
- `replace_in_the_project_skips_an_svg_...`: `read_only` alone also keeps the SVG, so it does not single out the `media::is` check; MP-3's own search test covers that text.
- `what_is_no_file_or_too_large_...`: "without being read" is shown by the message and zero decodes, not by timing or a read count.
- AC-1 "link" route has no test of its own; links.rs:688 calls `open_path`, which the command-line test uses.
- D-MP-5 "nearest from 200 %" is the window's drawing and is not checked here.

## What was checked and holds
- Guards are not vacuous: a lost `refuse` in a save route fails the `refused` assertion even though `Backing::External` still protects the file; the replace-claim test fails without `open_failed`; stale-answer, rename, unchanged-file, SVG reload, retry, gate and animation tests fail without the code they name.
- Expected values compared with the code: info lines, sizes, bitmap bytes, zoom steps, pan steps, drag offsets, dialog button order, wheel and press order under popups. No wrong expectation found.
- Waits are bounded and do not decide results, except the listing in the second finding. No real home folder, network or COLORTERM use found; decoders are faked for every SVG tab that is drawn.

## Rule check MP-3T
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | media_tests.rs, one `mod` line in lib.rs, the task notes |
| BASE-2 | pass | tests only; contracts used as they are at 8197096f |
| BASE-6 | pass | comments English, at most 3 lines a paragraph, no history |
| BASE-9 | pass | NASTY names, damaged, oversize and special files are fed in |
| BASE-16 | pass | `test_app`, `key`, `typ`, `two_places`, `wait_search`, `media::testing` reused |
| BASE-23 | pass | explorer Enter and click, palette, file.open, command line, restore; link shares `open_path` |
| BASE-27 | pass | temp folders, in-process server, held decoders end when the sender drops |
| BASE-32 | pass | D-MP-1, 4, 5 and 9 are what the tests expect |
| BASE-42 | fail | 300 ms listing wait not covered by the test, media_tests.rs:703 |
| BASE-56 | pass | helpers are each used by several tests or one clear setup |
| AC-1 | pass | routes above; tab name weakly asserted (fourth finding) |
| AC-2 | pass | half blocks, colour depth, `placed` area and offset; popups over pixels listed as not covered |
| AC-3 | pass | info line and every failure message |
| AC-4 | pass | keys, limits, arrows, wheel, drag, popups |
| AC-5 | pass | wake, loop, hidden tab |
| AC-8 | pass | real decoder on damaged files, panic, typing while loading |
| AC-9 | pass | OPS, quit and recovery, replace; gaps in the third finding |
| AC-10 | pass | 16 MiB limit and the link out of the folder |
| AC-11 | pass | changed, unchanged, deleted and back |
| SEC-MP-1 | pass | FIFO, socket, folder, oversize files |
| SEC-MP-3 | pass | gate of two, panic, cancel, one decode of thirty restored |
| SEC-MP-13 | pass | guard assertions fail without the guard; missed rows are minor |
| SEC-MP-14 | pass | event, reload, late answer, list after reconnect |
| SEC-MP-15 | fail | the link-question test cannot fail, media_tests.rs:1628 |
| USER-21 | pass | "never name the user's other projects, customers, hosts, key files, accounts or company": only `bob@devbox` and `devbox` |

## Re-check round 1

Scope: commit 7b42acea; production code read at HEAD. Nothing was compiled or run; red/green is traced by reading. No type error found by reading.

1. fixed (major, SEC-MP-15): the test reads `ConfirmDialog.message`; without `sanitize` in `ask_outside` (place_jobs.rs:686) it holds raw ESC and U+202E, so `contains("o^[[2J<U+202E>ut.png")` fails. The tab-label remark beside it is finding N1.
2. fixed (minor, BASE-42): `listed_row` creates the watch before asking again; `Hub::broadcast` sends a late listing to every watch set, the section root is expanded even on `WouldBlock`, and a first fetch still running makes the new ask wait for the next one, whose notice reaches the watch. A fresh answer puts the row there at once. No lost-announcement path found; `PATIENCE` bounds the loop.
3. fixed (minor, SEC-MP-13): paste and both Replace All rows reach `editable_doc`; without its read-only guard paste adds text and the two replace rows lose the refusal. Replace one and the late One answer do stop earlier: an empty document has no match, `replace_one` calls `step`, whose `no_text` filter says `find.no_file`; without the filter it says `find.no_results_for` and the row fails. `find.replace_open` without `no_text` warns and opens no project box, so `project()` fails. Server replace: without `replace_allowed` in `build_preview` the expected refusal notice is missing. The clipboard is the in-memory one of `test_app`.
4. fixed (minor, AC-1): only the cells of `tabs_strip()` are read, and a label is ` name ` followed by the close button.

### New findings

[minor] crates/vr-ide/src/media_tests.rs:1723 — N1: a tab label that is not cleaned still passes
Scenario: remove `sanitize` at ui/tabs.rs:104. The status bar draws the cleaned path (ui/status_bar.rs:276), so the screen still contains `a^[[2J<U+202E>b^G.png`; the frame drops the raw characters of the tab label, so `unsafe_text` passes too. No user sees a raw character, but the claim in `## Fix round 1` item 1 ("a tab label that is not cleaned fails too") does not hold. The round-0 suggestion that led to it was wrong.
Fix: also assert `tab_bar(&fx.app, &buf).contains("a^[[2J<U+202E>b^G.png")` in the open step.

## Rule check MP-3T (round 1)
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | 7b42acea changes media_tests.rs only, for the four findings |
| BASE-3 | pass | each changed assertion traced red with its guard removed; no run yet (batch mode); tab label gap is N1 |
| BASE-6 | pass | new comments mark traps, at most 2 lines, no history |
| BASE-27 | pass | temp folders, in-process server, in-memory clipboard |
| BASE-42 | pass | `listed_row` waits for the listing, bounded by `PATIENCE` |
| BASE-56 | pass | `fill_find`, `replace_no_match`, `listed_row`, `tab_bar` are small and used |
| AC-9 | pass | find, replace, paste and server project replace rows added; disks and tab checked after each |
| SEC-MP-13 | pass | guard assertions traced in finding 3 |
| SEC-MP-15 | pass | link question proven; no control character on screen or in notices; visible form of the tab label unproven (N1, minor) |

APPROVED MP-3T
