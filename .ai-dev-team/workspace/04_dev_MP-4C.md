# MP-4C SVG as text / as picture, New File svg, session: code

## Status
Fix round 2 done: both findings fixed, compile check clean. Not run: any test (batch mode). Tests of rounds 1 and 2 are for MP-4T.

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
- Round 2, every place job and dialog that finds its tab by document id (`DocRef`), and what a switch to the picture does to it. All of them hold the tab's own file as a key, so the picture goes behind a waiting one:
  - `start_save` and `finish_save` (ctrl+s, Save As, Replace, Keep mine, Save on close): own file and target.
  - `save_as_remote` and `answer_replace` checks: the own file is new in round 2.
  - `ask_change` check, `reload_remote`, `recheck_at`, `recheck_media`: own file. Reload asked during the read was dropped too; now it runs first.
  - `open_as_picture` itself: `picture_ask`.
  - dialogs with a `DocRef` (Save As, Replace, external change, close, deleted): `drain` waits while one is open, so the document cannot change under it; its answer is a waiting job then.
  - explorer rename, move and delete: found by path; they run first, the picture then takes the new path. The delete's list of unsaved documents (id and revision) never has a tab that could switch.
  - LOCAL: every job runs at once, none waits.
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
- No test, build or clippy run (batch mode). Snapshots expected to change: none.

## Tests for the gate
- Changed: `commands::search::open_again_tests::the_result_of_an_open_server_picture_that_failed_reads_it_again` (file renamed to `a.png`, since a result opens an SVG as text).
- New ones: MP-4T.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| AC-13 | pass | en.toml:113, 114, 786, 787 and vi.toml:110, 111, 782, 783; README and docs are MP-4D |
| AC-14 | pass | explorer_menu.rs:237, palette.rs:82, media_view.rs:80 (label), file.rs:805 (picture), session.rs:182, search.rs:1295 and 1318, links.rs:690; compiled, tests in MP-4T |
| SEC-14 | pass | SEC-MP-14: app.rs:986 `replace_doc` takes a new document; place_jobs.rs:739 `only_copy` refuses unsaved text and a file that is gone, asked again after the read; place_jobs.rs:554 `find_form` keeps one tab per path; reload and recheck in `## Readers` |
| USER-5 "One key per command, no alternative/fallback keys" | pass | no keymap file in the diff: both commands have no default key |
| USER-21 "code, comments, tests never name the user's other projects, customers, hosts, accounts or company; neutral placeholders." | pass | `git diff -- crates`: only `a.png` as a name |
| USER-25 "user texts use plain everyday language, short sentences" | pass | en.toml:786, 787, vi.toml:782, 783 |
| BASE-1 | pass | `## Files`: files of the board row only, plus the capabilities line |
| BASE-2 | pass | `open_path`, `open_at`, `open_at_then` and `DialogAction::OpenOutside` keep their signatures |
| BASE-3 | pass | tests come with MP-4T (board row); `## Failure cases` and `## For the tests` are its input |
| BASE-4 | pass | `## Commands`, rounds 1 and 2 included |
| BASE-5 | pass | the check ran through `run-heavy.sh` (`## Commands`) |
| BASE-6 | pass | `rule-checks.sh comments MP-4C`: every line tagged `other`, none `history`, `names-next-line` or `long-block` |
| BASE-7 | pass | no commit made |
| BASE-9 | pass | file.rs:794, 805 and explorer_menu.rs:305 check the tab or row again before they open |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | the check ran as a background task, no wait loop |
| BASE-16 | pass | `## Reuse` and `## Fix round 1`; one line added to `.ai-dev-team/capabilities.md` |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | `## Progress` |
| BASE-20 | pass | `candidates` and `ask_outside` changed: every caller found by grep (palette.rs, media.rs, place_jobs.rs); round 2: `replace_doc` has three callers, two set the active tab themselves, `show_picture` leaves it on purpose |
| BASE-23 | pass | `## Readers`, last line, and `## Files`: menu, palette, label, search, link, New File, session; LOCAL and SSH both in file.rs:775; "Open as Picture" LOCAL and SSH both in `to_picture`, place_jobs.rs:653 |
| BASE-24 | pass | no index or history command |
| BASE-32 | pass | D-MP-1, D-MP-3, D-MP-12 kept (`## Decisions`) |
| BASE-34 | pass | round 1: the guard refused one read-only search (a shell loop with `sed -n`) as a file-writing script; the same lines were read with plain `grep` calls, nothing was written by either |
| BASE-38 | pass | rustfmt on changed files only; `git status` shows no other file |
| BASE-47 | pass | `## Readers`, round 2 list of every job that finds its tab by document id |
| BASE-54 | pass | build output and log only in `qa-artifacts/MP-4C/` and `qa-artifacts/MP-4C-r1/` |
| BASE-56 | pass | one flag through the existing routes; no option or setting added; round 2: one number per tab and one queue end, no option |
| COST-1 | pass | `run-heavy.sh cargo check` only |
| COST-2 | pass | no test, build or clippy run |
| COST-3 | pass | no sleep or polling; the end of the check was announced |
| COST-5 | pass | the background check ended; nothing left running |
| COST-8 | pass | batched reads, edits in one pass; the refused search is under BASE-34 |
| COST-16 | pass | check output in `qa-artifacts/MP-4C/check.log` and `qa-artifacts/MP-4C-r1/check.log`, `check-r2.log` |
| COST-31 | pass | `## Failure cases`, `## New states (round 1)`, `## New states (round 2)`, `## Self-review` |
| COST-37 | pass | `RUSTC_WRAPPER=sccache`, target dir of the task |
| COST-38 | pass | the check ran after the last edit; `## Tests for the gate` |

n-a: BASE-8 (no new dependency) · BASE-10 (merged into COST-26) · BASE-12, BASE-13 (nothing outside the repo, nothing untracked deleted) · BASE-15 (no process stopped) · BASE-17, BASE-22 (no toolchain change, no new config or key name) · BASE-21 (no secrets)
n-a: BASE-25 (batch mode: the brief forbids clippy here, the guard runs at the gate) · BASE-26, BASE-28, BASE-36, BASE-39 (no rewrite, third-party code, app scope or schema) · BASE-27 (no test written) · BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-41, BASE-43 (no browser, shared data, container or other environment)
n-a: BASE-35, BASE-45, BASE-52 (leader records) · BASE-37, BASE-46, BASE-48 (no runtime defect, runtime evidence or machine state reported) · BASE-42, BASE-44, BASE-53, BASE-55 (no test settings, fake backend, stored server value or web screen) · BASE-49 (no program's usage had to be looked up) · BASE-50 (no draft test or temporary file in the project) · BASE-51 (no experiment on a project file)
n-a: COST-4, COST-9 (merged) · COST-6, COST-7, COST-13 (no audit, page read or script kept) · COST-10, COST-11, COST-15, COST-18, COST-26, COST-28 (no test run in batch mode, no goldens) · COST-39 (no test written)
n-a: COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules) · COST-17, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-30 (no images, sweep, re-check, long run, load or review)

DONE MP-4C
