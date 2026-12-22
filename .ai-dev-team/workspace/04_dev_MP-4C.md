# MP-4C SVG as text / as picture, New File svg, session: code

## Status
Fix round 3 done (escalation): root cause found and closed in place_jobs.rs, two tests for it and two test findings of the MP-4T review in media_svg_tests.rs, compile check clean. Not run: any test (batch mode).

## Progress
- 13:05 first developer: read spec AC-14 and the open, reload, session, search, link and menu code.
- 13:09 core routes edited in app.rs, place_jobs.rs, media.rs, commands/dialog.rs; hand-over.
- 13:11 second developer: notes, diff and the named functions read.
- 13:13 items 1 to 12 written (commands, palette, explorer menu, label, search, links, New File, session, texts).
- 13:14 rustfmt on the 14 changed Rust files, compile check started; diff read against AC-14, SEC-MP-14 and the readers.
- 13:15 first check clean; notes and capabilities line written.
- 13:16 one comment wrapped in media.rs, second check clean.
- 13:23 fix round 1: findings 1 to 3 and the open point changed, compile check started.
- 13:26 check clean, notes finished.
- 13:33 fix round 2: both findings changed, compile check started.
- 13:39 check clean; one comment shortened, check run again.
- 13:43 check clean, notes finished.
- 13:53 fix round 3 (escalation): review rounds 1 and 2, the notes, place_jobs.rs (queue, open, switch, save, Save As, reload, check), the explorer's rename and the test helpers read.
- 14:00 root cause written down (`## Fix round 3`); two test findings of the MP-4T review joined the round.
- 14:05 `doc_key` and its three uses in place_jobs.rs; two tests, their helpers and the two test findings in media_svg_tests.rs; rustfmt on both files.
- 14:06 compile check started as a background task; `cargo fmt --all --check` and the comment check clean; notes written while it ran.
- 14:10 check clean (exit 0, no warning).
- 14:11 notes finished; `rule-checks.sh notes-table` prints ok.

## Files
All under `crates/vr-ide/src/`:
- `app.rs`: `open_path` (919) and new `open_text` (924) call private `open_form` (928); `replace_doc` (986) puts a freshly opened document in a tab; `warn_read_only` (1014) taken out of `add_doc`.
- `place_jobs.rs`: `later_waits` (193), `open_text_at_then` (543), `find_form` (554), `open_form` (558), `open_as_picture` (629), `keep_text` (642), `to_picture` (653), `only_copy` (739), `show_picture` (755), `finish_open` (816), `target_keys` (1427) and `ask_outside` (891) with `as_text`.
- `media.rs`: `svg_name` (506), `svg_picture` (511), `svg_text` (516); `Media.text_at` (113); a press on it in `handle_mouse` (1562).
- `ui/media_view.rs`: `info_line` (80) draws the label.
- `commands/file.rs`: `OPEN_AS_TEXT` (59), `open_as_text` (775), commands `file.open_as_text` (794) and `file.open_as_picture` (805).
- `commands/dialog.rs`: `DialogAction::OpenOutsideText`.
- `commands/explorer_menu.rs`: `MenuAction::OpenAsText` (50), `is_svg` (261).
- `commands/palette.rs`: `candidates(app)` (82).
- `commands/search.rs`: `open_result` (1281), `editor_mark` (1210); `open_again_tests` uses `a.png`.
- `commands/explorer.rs`: `created` opens through `file::open_as_text` (3120).
- `commands/find.rs`: `FindBar::forget_matches` (143).
- `links.rs` `run` (690), `session.rs` `TabState.as_text` (182, 503, 995), `place_table.rs` (47), `i18n/en.toml`, `i18n/vi.toml`.
- `.ai-dev-team/capabilities.md`: one line.

## Decisions
- `nav.goto_line` over a picture stays refused (D-MP-12; dialog_tests.rs `goto_line_asks_nothing_over_a_picture`). "Points to a line" covers search results and terminal links with a line.
- Palette commands are hidden, not dimmed, where they do not apply.
- "Open as picture" is also refused when the text tab's file is gone from disk (`media.gone`): the tab holds the last copy.
- A server tab is never in the session file, so the session keeps the choice for LOCAL files only.
- The label runs the command `file.open_as_text` instead of a second route: it always stands for the active tab.
- The title stands once, in `OPEN_AS_TEXT`; menu and label show it through `App::cmd_title`.
- Deviation from the hand-over design: none in behaviour.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| open routes | app.rs, place_jobs.rs | same functions with an `as_text` flag |
| wait behind a job on the file | place_jobs.rs `blocked`, `defer` | reused |
| find a tab again after a wait | commands/dialog.rs `DocRef` | reused |
| forget git answers of a place | git.rs `forget_doc_at` | reused |
| click area | media.rs `play_at` | same pattern, `text_at` |
| localized title | app.rs `cmd_title` | reused |
| open then give the editor the keys | commands/explorer.rs `created` | moved into `file::open_as_text`, `created` calls it |
| round 3: a key that names no file | place_jobs.rs `untitled_shadow` (a name with a NUL byte) | same idea in `doc_key` |
| round 3: put the picture behind later jobs | place_jobs.rs `later_waits`, `blocked`, `PlaceJobs.last` | reused unchanged; only the keys grew |
| round 3: a job the test ends itself | remote_file_tests.rs (a `run_paths` probe with its own work), media_svg_tests.rs `Held` | `busy` in media_svg_tests.rs, on `place_jobs::run_paths` |
| round 3: Save As, wait for the queue, document ids in a test | media_svg_tests.rs `save_as`, `quiet`, `documents`, `is_text_of`, `is_picture_tab_of` | reused |
| round 3: rename a server's file as the explorer does | media_tests.rs `Fx::rename` (private to it) | `explorer::rename_in_at` called directly, one call |

## Readers
Read in the code, not tested:
- Late answer of a picture's worker: `media::apply` finds the tab by document id, so it is dropped after a switch.
- `recheck_media`, `recheck_at`, `reload_remote`: hold a `DocRef` (id), so an answer begun before a switch finds no tab.
- `App::recheck`, `recheck_at`, `reload_doc`, `reload_remote`: ask `media::is` (the view), never the file name, so an SVG open as text stays text.
- `media::renamed`: touches only tabs that have a media `Tab`.
- Project replace: a preview made over a picture has an error and is skipped; one made over the text finds an empty buffer after a switch to the picture ("edited since the preview").
- `RemoteFs::read_media` does not move the version a save expects; `open_doc` does, and the text is always read again on a switch.
- `Media.drag` when a server's answer replaces the picture during a pan: safe, no change needed. `handle_mouse` takes `drag` at the release before it looks at the tab, so the release always ends the pan. A drag event in between finds no active media tab and goes to `App`, where `dragging` is false, so no text is selected.
- `App.dragging` when text becomes a picture during a text selection: the release ends no pan, so `handle_mouse` hands it to `App`, which clears it.
- `App.media.placed`: cleared at each frame (ui/mod.rs:50), so no picture stays over the text.
- `Media.text_at`: set at each frame of a media tab; `handle_mouse` reads it only when the active tab is an SVG picture.
- Find box matches: `replace_doc` drops the cache key.
- Late search answer: `editor_mark` holds no `TabMark` over a picture; a tab switch by the user still shows in `tab_switches`.
- File watch: `replace_doc` keeps the path and the place, so the watch stays valid.
- Session restore: the tab is new, so `docs.len() - 1` is still the opened one.
- Callers left on `open_path` / `open_at`, a picture on purpose: explorer Enter and click, Open File, Go to File, recent files, welcome page, command line, links without a line.
- Round 3 (replaces the round 2 list, whose sentence "all of them hold the tab's own file as a key" was wrong once the tab got a new path). "Open as Picture" (`show_picture`) is the only step that gives a text tab a new document. Every place job and dialog that finds its tab by document id (`DocRef`) or by path, and what that step does to it:
  - By document, and the document is one of its keys (`doc_key`), so the picture goes behind it whatever path the tab has by then: `start_save` and `finish_save` (ctrl+s, Save As, Replace, Keep mine, Save on close); the Save As check in `save_as_remote`; the second check of `answer_replace` (both through `target_keys`); `to_picture` itself, which also has `picture_ask`.
  - By document, with the tab's file as its only key: the check of `ask_change`, `reload_remote`, the running part of `recheck_at` and of `recheck_media`. Each has its own path check and ends when the tab's path is no longer the one it was asked for, so a new path ends it with or without a switch; with the same path the picture waits behind it by the file. None of them writes a file. Text typed and not saved is kept by `only_copy` (asked when the switch starts and again at its read's answer), not by the order of jobs, so a save question that never comes cannot lose text.
  - By path: explorer rename, move and delete (`run_paths`), the start of `recheck_at`, `open_form`. Each acts on the tab that has the path when it starts. Asked before the picture, it runs first and the picture takes the new path; asked after it under a name the tab no longer has, the server refuses it and its own message says so. The delete's list of unsaved documents (id and revision) never has a tab that could switch.
  - Dialogs with a `DocRef` (Save As, Replace, external change, close, deleted): `drain` waits while one is open, so the document cannot change under it; its answer then becomes one of the jobs above.
  - LOCAL: every job runs at once, none waits.
- Round 3, `doc_key`: read by `PlaceJob::shares` only (through `blocked`, `later_waits` and the order test in `drain`). `recheck_media` takes the file from `keys.first()`; its keys come from `recheck_at` and hold no document. The key is never sent to a server and never shown (the notice shows `what`).
- Round 2, `View.picture_ask`: read by `asked_tab` and `finish_open` only; a new `View` starts at 0; not in the session file.
- Round 2, active tab: a search result's `TabMark` sees no extra switch from a late picture.
- Round 1, `App.recent`: read by the welcome page and `/recent`; text over a picture now moves the file up there, LOCAL only (`open_form` in app.rs is LOCAL). A server path still never gets there.
- Round 1, `disk_state` set to `DeletedOnDisk` by `open_as_picture`: the later event of the same deletion finds the state unchanged, so no second notice; tab bar and status bar show the mark as after a failed reload.
- Round 1, version a save expects: `read_media` does not move it, so a refused switch leaves the next save as it was.

## Failure cases
All tests are MP-4T's, in `media_svg_tests.rs`, for LOCAL and SSH unless noted:
- switch by menu, palette and label: one tab, same position, editable, saves the file, picture's worker answer dropped
- the switch fails (file gone, link down): the picture stays, one message, a second try works
- switch asked twice while a job holds the file (`place_jobs::hold`): one text tab
- open as picture with unsaved text or a deleted file: refused with the message, text kept
- open as picture waiting behind a job, text typed or tab closed meanwhile: refused or dropped
- external change, reload and recovery on the text tab: stays text
- search result and terminal link with a line: text at that line, also over an open picture; a link without a line: picture
- SSH result while the picture is the active tab: the match is selected
- link out of the server's folder: asked (`DialogAction::OpenOutsideText`), a yes opens text
- New File x.svg: text tab
- session: text and picture both come back; an old file without the field gives a picture; a picture or other file writes no `as_text` (LOCAL)
- palette and menu offer each command only where it applies; the menu item is absent on a folder, another kind of file and a server's link, dimmed on a section that is not connected
- each command run by a key on a file that is no SVG, also with no tab: the `media.svg_only` message, nothing else changes; on an SVG already in the asked form: no message, nothing changes
- label visible in a narrow window, also while loading and after a failure; a press on it starts no pan; no label on a PNG or a video
- the same path on two places: only the asked one switches
- find box open, file changed on disk to other text of the same length between two switches: the new matches show
- release of the mouse after a server's answer replaced the picture during a pan: `app.media.drag` is `None`, no text selected

Round 3 (the brief's list), written before the code:
- a job that finds its tab by an id or path that another job changes: test `media_svg_tests.rs::a_save_as_asked_after_the_picture_is_done_when_a_rename_came_first` and `media_svg_tests.rs::a_second_save_as_asked_after_the_picture_is_done_too`
- a queue in which two jobs wait on each other for ever: the same two tests end in `quiet`, which fails when a job never leaves the queue; two asks on one tab: existing `media_svg_tests.rs::a_late_picture_leaves_the_tab_the_user_went_to`. By the code: a job waits only for entries before it; the picture moves back only behind a later entry and then has none after it
- a claim that is not released on error, closed tab or dropped link: n-a: there is no claim beside the list entry. The document is one more key of the entry, and an entry leaves the list before its answer is applied, on an error, on a worker that ends without an answer, and in `clear`
- a test that passes without the guard it names: both new tests look at the tab right after the rename's or the first Save As's answer was applied, where the old code either shows the picture or reads for it; see `## Fix round 3`
- a test bound to a short real time: n-a for the result: the two held files are jobs that end when the test drops their sender; `PATIENCE` only bounds a wait that never ends

## For the tests
- Routes: `App::open_text` app.rs:924; `place_jobs::{open_text_at_then 543, open_as_picture 629}`; `commands::file::open_as_text` file.rs:775; `run(&mut app, "file.open_as_text")` and `"file.open_as_picture"`.
- State: `media::{svg_picture 511, svg_text 516, is, tab}`; `app.media.text_at` media.rs:113 (cells of the label after a frame); `app.media.drag`.
- Queue: `place_jobs::hold` place_jobs.rs:779, then `place_jobs::drain` place_jobs.rs:319.
- Pictures: `media::testing::{decode_with, settle, started, working, has_picture, kept_tabs, image}` in media.rs; `media::ensure`, `media::info`, `media::message`.
- Search: `open_result` is private to search.rs; use a real search with `search_tests::wait_search` and Enter, or a test in `open_again_tests` (search.rs:2953).
- Links: `links::run` is private; the ways in are those links_tests.rs uses.
- Session: `session::{Session, TabState}`, `snapshot` and restore as session_tests.rs uses them.
- Importable helpers: `explorer_tests::two_places`, `slash_tests::{key, typ, notices}`, `app_tests::{press, run, test_app}`. `Fx`, `local`, `server`, `both`, `show`, `click` of media_tests.rs are private to it.
- docs/keymap.md needs both command IDs in its table of commands without a default key (MP-4D).

## Self-review
The whole final diff was read once against AC-13, AC-14, SEC-MP-14 and the failure cases of the brief.
- `created` in commands/explorer.rs had the same open-then-focus code as the new `open_as_text`; it now calls it.
- The label called its own open route in the first design; it runs the command, so guard, message and route are one.
- One tab per path: text over a picture goes through `replace_doc` (app.rs:975, `finish_open`); picture over text through `replace_doc` in `show_picture`; every other open finds the tab by path and place.
- No flag of an old document is changed: `replace_doc` takes a new `Document` and drops the old one.
- Known and accepted: a server file whose tab was closed while its text was on the way opens in a new tab, as every open on a server does.
- Round 1: the diff of the three files read once against the findings, the failure cases and `## New states`. LOCAL keeps its direct route (`media::open` looks at the file itself). `seen` was the first idea for the check; it refuses a permitted link out of the folder, `read_media` does not.
- Round 2: the diff of the four files read once against both findings, the failure cases and `## New states (round 2)`. Two picture requests that each let the other go first would never end; the number per tab rules that out.
- Round 3: the diff of place_jobs.rs and media_svg_tests.rs read once against the finding, the brief's failure cases, `## Readers` and `## New states (round 3)`.
  - The reviewer's way (the keys the switch was queued with) was traced first and leaves a rest: rename the file, rename its folder, picture, Save As. The Save As then holds a path that is neither the one the switch was queued with nor the one the tab has. So the order is now by the document, which no rename changes.
  - First idea for the tests was to cut the link again and apply one answer; under a cut link the rename's answer also re-reads the explorer and re-registers the watch, which I could not run here. The tests hold two files with jobs of their own instead, on a link that answers.
  - Checked that the new key changes no existing count: two jobs of one document always shared the tab's file already, except after a new path or on a document without a file (two Save As of one untitled document now run one after the other, in the order asked).
  - A comment I wanted on `PlaceJob.keys` was refused by the comment guard (the block there is longer than 3 lines already); the sentence is on `doc_key` instead.

## Fix round 1
| Finding | Reply | Change | How a test sees it |
|---|---|---|---|
| 1 major, "Open as Picture" gives up the text without a connection | fixed | `open_as_picture` (place_jobs.rs:613): an SSH tab whose place is not `connected` gets one `rfile.not_opened_disconnected` warning and stays as it is | SSH text tab, link down, command: same document id, same text, one notice; link up, command again: a picture |
| 1, open point: deleted a moment ago, event not here yet | fixed | the server's file is read once in a place job (`read_media`, no consent given); the text goes only when that read worked and the tab still holds no only copy (`only_copy`, 677) | delete the file on the server, do not send its event, command: same document id and text, `media.gone` once, `disk_state` is `DeletedOnDisk` |
| 2 minor, recent files | fixed | `open_form` calls `remember_recent` after `replace_doc` (app.rs:971) | LOCAL picture, other files opened after it, `open_text`: the SVG is first in `app.recent` |
| 3 minor, false message | fixed | `as_text` (file.rs:799) does nothing on an SVG open as text, `as_picture` (file.rs:809) nothing on an SVG picture | command twice: no `media.svg_only`, same document id; on a text file or without a tab the message still comes |

Reuse: `connected`, `run_on`, `defer`, `DocRef`, `is_disconnected`, `RemoteFs::read_media`, the keys `rfile.not_opened_disconnected` and `media.gone`; no new text.

## New states (round 1)
The read of a server's file before the switch (place job on that file):
- text typed meanwhile: `only_copy` refuses, text kept, one message
- tab closed, or another path in the tab: the answer is dropped
- asked twice: the second waits behind the first and then finds a picture, nothing happens
- link lost during the read: the disconnected message, text kept; a dropped job list (`clear`) leaves the text too
- file gone or unreadable: message, text kept
- slow server: the shared "waiting" notice; the read has the time limit of every server read; the switch comes later, also when another tab is active by then, as every late open does
- quit: nothing is written, nothing to undo

## Limits
- The file can still be deleted on the server between the good read and the picture's own first read (the next frame). That window is not closed.
- An SVG is sent twice on a switch over SSH (the check, then the picture), once more for each time a later request goes first; at most 8 MiB each.
- A link out of the server's folder whose permission was not given in this session keeps its text and shows the error; it is not asked for from this command.
- Round 3: a Save As that still waits when the user closes its tab ends without a message, as every job of a closed tab does (`finish_save` says so in its comment). Not part of this finding and not changed.
- Round 3: a waiting reload or save question is not ordered by the document; see `## Readers` for why nothing is lost there.

## Fix round 2
Line numbers of place_jobs.rs, app.rs and commands/** in `## Files`, `## For the tests` and here are those after round 2; the round 1 table keeps its own.

| Finding | Reply | Change |
|---|---|---|
| 1 major, a request lost behind the picture's read | fixed | waiting jobs on the file go first: `to_picture` (place_jobs.rs:653) looks with `later_waits` (193) when it starts and again at the read's answer, and puts itself at the end of the queue (`PlaceJobs.last`, moved there by `drain`). Nothing is dropped: the save runs, then the picture is shown |
| 1, the reverse order | fixed | the Save As check and the second check of the replace question also hold the tab's own file (`target_keys`, 1427), so the picture waits behind them |
| 1, text chosen during the read | fixed | `View.picture_ask` (app.rs:153) is the last "Open as Picture" of the tab; `keep_text` (642) clears it when the text is chosen, and the older answer then changes nothing |
| 2 minor, SVG over the limit | fixed | the SSH read asks with `MAX_SVG_FILE` (701), LOCAL had the same gap and looks at the size first (`show_picture`, 755); message: name and `media.too_large`; the text stays |

Found with the same question and fixed here:
- picture chosen again while its text is on the way (SSH): the late text no longer replaces it (`finish_open`, 842).
- a late picture made its tab active again after the user went to another tab: `replace_doc` no longer changes the active tab; the callers that open do.

What a test sees (SSH unless noted; `logo.svg` saved text tab, the read or check held):
| Case | Result |
|---|---|
| picture, then Save As `copy.svg` | `copy.svg` on the server with the text; one tab, path `copy.svg`, at the end a picture |
| picture, then Save As over an existing file, Replace | the file is replaced, then the picture; Cancel: `logo.svg` as a picture |
| Save As check running, then picture | the same two results |
| picture, then Save As `copy.txt` | the file is written, the tab stays text, one `media.svg_only` notice |
| picture, then type and save | saved, then the picture; typed and not saved: text kept, `media.svg_unsaved` once |
| picture, then a search result with a line, "Open as Text" in the menu, or `file.open_as_text` by a key | text tab, same document id, also after the answer |
| the same, then picture again | a picture |
| picture asked twice | one tab, a picture, the queue is empty (`pending` is 0) |
| picture tab, "Open as Text", then `file.open_as_picture` by a key before the text comes | stays a picture |
| picture, then another tab chosen | that tab stays active, `logo.svg` is a picture |
| SVG of `MAX_SVG_FILE` + 1 bytes, LOCAL and SSH | text kept, same document id, one error that ends with `media.too_large` |

## New states (round 2)
`View.picture_ask` and the picture put at the end of the queue:
- tab closed: the document is not found, nothing happens. Workspace or place left: `clear` drops the queue; `last` is only filled while `drain` applies an answer, and is empty after it.
- a second request on the tab has a new number; the older one ends at its next step, so two of them never wait for each other.
- error of the save before it: the save's own message; the picture is then decided with the tab as it is (unsaved text or a deleted file keeps the text).
- a question of the save open: the queue is held as for every job; after the answer the save goes first again.
- link lost: the disconnected message, text kept. Quit: nothing is written by the switch.

## Fix round 3
Escalation. Line numbers of place_jobs.rs here are those after round 3.

Root cause: a job finds its tab by the document's id, but the queue orders jobs by file paths. The two were taken for the same thing ("every such job shares the tab's file"). A tab's path changes while jobs wait (explorer rename, Save As), its document id changes only at the switch to the picture. So a Save As that was queued under the old name and the switch that starts under the new name shared no key, the switch went first, and the Save As then looked for a document that was gone. Rounds 1 and 2 each added one more path to compare; the class stays open as long as paths stand in for the tab.

| Finding | Reply | Change |
|---|---|---|
| major, Save As dropped when the tab got a new path before the switch starts | fixed, by the document instead of the queued keys | `doc_key` (place_jobs.rs:203): the tab's document as one more key of a job. `to_picture` (677), `start_save` (1021) and `target_keys` (1435, both Save As checks) hold it. `blocked`, `later_waits` and `drain` are unchanged: the switch now goes behind every waiting save or Save As of its tab, and waits for a running one, whatever name the tab has |

Not taken: the reviewer's way (hand the switch the keys it was queued with). It closes the two listed cases but not the class: after "rename the file, rename its folder, picture, Save As" the waiting Save As holds `dir/b.svg`, the switch was queued with `dir/a.svg` and starts on `dir2/b.svg`.

Asked in every order while the link hangs (rename R, Save As S, picture P, "Open as Text" T, search result with a line L):
- S after P, any R or S before P: S is written, then the picture (new). R after P: R first, the picture takes the new name (as before).
- P after S: P waits for S (as before, now also by the document).
- T or L after P: `keep_text` ends P, the text stays (as before). P after T or L: the picture.
- typed text: `only_copy` refuses P with one message, at its start and at its read's answer (as before); a save asked with it runs first, then the picture.
- a save that fails: its own message, text kept or the picture decided with the tab as it is.

What the new tests see (SSH, `a.svg` saved and open as text; the tests hold `a.svg` and `copy.svg` with jobs of their own):
| Case | Result |
|---|---|
| rename to `b.svg`, picture, Save As `copy.svg`; `a.svg` let go | tab is `b.svg`, still text, same document id; a notice says the open of `b.svg` waits for the earlier call |
| then `copy.svg` let go | `b.svg` and `copy.svg` on the server with the text, nothing on the other place, one tab, `copy.svg` as a picture |
| Save As `b.svg`, picture, Save As `copy.svg` | the same two results |

Red without the fix, by the code (nothing was run): after the first answer the old `to_picture` has the keys {`b.svg`} and the waiting Save As {`copy.svg`, `a.svg`}, so it does not move back. It then either shows the picture (the tab is no text, `is_text_of` fails) or its read still runs (the notice says "waiting for the server", not "waits for the earlier server call"). The Save As cannot start meanwhile, because `copy.svg` is held, so no order of answers lets the old code pass.

Test findings of the MP-4T review, same file:
| Finding | Reply | Change |
|---|---|---|
| 1 minor, `a_switch_asked_twice_...` stays green when the label's press is ignored | fixed | after the press: three jobs wait (the held file, the command, the press) |
| 2 minor, the reverse order of `picture_and_save_as` goes red only by reply order | fixed | `picture_and_save_as` asserts for both orders that exactly one of the two requests says "waits for the earlier server call"; side by side both say "waiting for the server". Red when neither the tab's file nor its document is among the check's keys |
| 3 minor, shared helpers | left alone, as the leader said |

Expected values after this round: no count of waiting jobs changed (`hold_switch` 1, `picture_and_save_as` 2, the check test at least 3).

## New states (round 3)
One more key per job (`doc_key`), no new job, thread or stored value:
- quit, workspace or place left: `clear` drops the entries with their keys.
- tab closed: the entry still leaves the list at its turn; its `DocRef` finds nothing, as before.
- error or a worker that ends without an answer: the entry is removed before the message.
- link lost: each job gives its own disconnected message; the picture after a failed save looks at the tab again.
- a second request on the tab: it shares the document, so it waits its turn; two Save As of one tab now run in the order asked even when the tab was renamed between them.
- input changing (the path): this is the case the key is for.
- a call that never returns: the entry stays, and the picture waits behind it, as behind any job on its file; every server call has its deadline.

## Commands
- `rustfmt --edition 2024` on the 14 changed Rust files.
- `run-heavy.sh cargo check -p vr-ide --all-targets`, full output in `qa-artifacts/MP-4C/check.log`:
```
    Checking vr-ide v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 9.28s
exit 0
```
  This is the second run, after the last edit (a comment wrapped in media.rs); the first one also ended with exit 0 and no warning.
- Round 1: `rustfmt --edition 2024` on app.rs, place_jobs.rs and commands/file.rs, then the same check (13:26, after the last edit at 13:23), no warning, full output in `qa-artifacts/MP-4C-r1/check.log`:
```
    Finished `dev` profile [unoptimized] target(s) in 26.07s
exit 0
```
- Round 2: `rustfmt --edition 2024` on app.rs, place_jobs.rs, commands/file.rs and commands/search.rs, then the same check (13:43, second run, after the last edit at 13:39, a comment in app.rs), no warning, full output in `qa-artifacts/MP-4C-r1/check-r2.log`:
```
    Finished `dev` profile [unoptimized] target(s) in 20.22s
exit 0
```
- Round 3: `rustfmt --edition 2024` on place_jobs.rs and media_svg_tests.rs (14:05, the last edit of both), then the same check through `run-heavy.sh` as a background task (ended 14:10), no warning, full output in `qa-artifacts/MP-4C-r3/check.log`:
```
   Compiling vr-remote v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-remote)
    Checking vr-ide v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 10.44s
exit 0
```
- Round 3: `cargo fmt --all --check` (14:06, after the last edit), output in `qa-artifacts/MP-4C-r3/fmt.log`: no output, exit 0.
- Round 3: `rule-checks.sh comments MP-4C`: every line tagged `other`.
- No test, build or clippy run (batch mode). Snapshots expected to change: none.

## Tests for the gate
- Changed: `commands::search::open_again_tests::the_result_of_an_open_server_picture_that_failed_reads_it_again` (file renamed to `a.png`, since a result opens an SVG as text).
- New ones: MP-4T.
- Round 3, in `media_svg_tests.rs`, compiled, not run:
  - new `a_save_as_asked_after_the_picture_is_done_when_a_rename_came_first`: explorer rename, picture, Save As while the tab's file is busy. Fails when the switch does not go behind a Save As that was queued under the tab's old name.
  - new `a_second_save_as_asked_after_the_picture_is_done_too`: Save As, picture, second Save As. Fails for the same reason; both run `a_new_name_then_the_picture_then_save_as`.
  - changed `a_switch_asked_twice_while_the_file_is_busy_gives_one_text_tab`: also fails when the label's press asks nothing.
  - changed helper `picture_and_save_as` (used by `save_as_and_the_picture_asked_together_are_both_done` and `a_replace_question_between_the_two_is_answered_before_the_picture`): also fails when the two requests run side by side.
  - If one of the new tests is red at the gate, look first at: the count of five waiting jobs (two held files, the rename or first Save As, the picture, the Save As); the notice text `b.svg: waits for the earlier server call` (it relies on the server's path being shown as `b.svg`); each held file costs one wait of 300 ms (`JOB_WAIT`) when it is asked.

## Rule compliance
Round 3. Earlier rounds' tables are in the commits of those rounds.

| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `git status --short`: of the product tree only place_jobs.rs and media_svg_tests.rs changed; app.rs, commands/file.rs, commands/search.rs, media.rs and media_video_tests.rs not touched |
| BASE-2 | pass | no signature, command, text or file format changed; `doc_key` is private and only widens the keys of three jobs |
| BASE-3 | pass | `## Fix round 3`, "Red without the fix": reasoned from the code, nothing run (batch mode) |
| BASE-4 | pass | `## Commands`, round 3 |
| BASE-5 | pass | the check ran through `run-heavy.sh`; it ended with exit 0, nothing is running |
| BASE-6 | pass | `rule-checks.sh comments MP-4C`: only `other`; the three new comments are English, at most 3 lines, say a trap, no history |
| BASE-9 | pass | unchanged second look at the read's answer (place_jobs.rs:712 to 720: tab, choice, waiting jobs, path, unsaved text); `later_waits` there now also sees a job that holds the document |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | the check was a background task; the turn ended until its end was announced |
| BASE-16 | pass | `## Reuse`, round 3 rows |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | `## Progress`: first round 3 line at 13:53, before the first edit |
| BASE-23 | pass | menu, palette, label and key all end in `open_as_picture` → `to_picture` (677); Save As dialog, Replace answer, `file.save_as` with a path, ctrl+s and Save on close end in `target_keys` (1435) or `start_save` (1021); search result and "Open as Text" keep `keep_text`; rename is found by path (`## Readers`) |
| BASE-24 | pass | no index or history command; only `git status` and `git diff` |
| BASE-25 | pass | clippy (the workspace guard) not run: batch mode, it runs at the gate. `cargo fmt --all --check`: no output, exit 0 (`## Commands`) |
| BASE-27 | pass | the new tests use `window(true)`: temporary folders of `two_places`, an in-process server |
| BASE-32 | pass | D-MP-3 and D-MP-12 not touched: `only_copy`, `media.gone`, the session and Go to Line are as before |
| BASE-38 | pass | `rustfmt` on place_jobs.rs and media_svg_tests.rs only |
| BASE-42 | pass | the held files end when the test drops their sender; `PATIENCE` only bounds a hang; no result depends on an answer within `JOB_WAIT` |
| BASE-47 | pass | `## Readers`, the round 3 list: by document with the key, by document with the file only, by path, dialogs, LOCAL |
| BASE-54 | pass | logs and the copy of the notes in `qa-artifacts/MP-4C-r3/`; target dir `qa-artifacts/MP-4C-r1/target-dev` as the brief names it |
| BASE-56 | pass | one private function of one line and one key more in three places; no new field, parameter, state or text |
| COST-1 | pass | one `run-heavy.sh cargo check`, started once |
| COST-3 | pass | no sleep, no reading of the running task's output |
| COST-5 | pass | nothing left running |
| COST-8 | pass | batched reads; one refused edit (BASE-6 guard on `PlaceJob.keys`) dropped, not routed around |
| COST-16 | pass | `qa-artifacts/MP-4C-r3/check.log`, `fmt.log`; only their summary read |
| COST-26 | pass | only the round's two files and the functions they call were read and changed |
| COST-31 | pass | `## Failure cases` (round 3 list, before the code), `## New states (round 3)`, `## Self-review` |
| COST-38 | pass | only the check, after the last edit (14:05, check ended 14:10); `## Tests for the gate` |
| AC-14 | pass | both forms stay reachable in the same tab; the form asked last wins (`## Fix round 3`, orders); compiled, tests at the gate |
| SEC-14 | pass | SEC-MP-14: the switch still puts in a fresh document (`show_picture`), refused over unsaved text at its start and at its answer; no route to an editable placeholder added |
| USER-21 "README, docs, code comments, tests, test data, snapshots, mockups, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company" | pass | new names in code, tests and notes: `a.svg`, `b.svg`, `copy.svg`, `busy` |

n-a: AC-13 (no text added or changed; the used keys `rfile.queued`, `rfile.job_open` exist in en.toml and vi.toml)
n-a: BASE-15 (no process stopped) · BASE-51 (no red-proof mutation, debug line or experiment on a project file: batch mode allows no run; the copy in `qa-artifacts/MP-4C-r3/` is of the notes)

DONE MP-4C

