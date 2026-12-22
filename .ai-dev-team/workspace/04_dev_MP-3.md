# MP-3 Media tab (images, SVG, keys, mouse, save guards)

Status: fix round 1 complete (`## Fix round 1`). No test has been run (batch mode).

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, TaskStop, SubagentHandback (Agent not used). Skills: `ai-dev-team:implementation` loaded; of `ui-ux-design` only the check lists were read (`authentic-design.md` §5, `ease-of-use.md` §3).

## Commands
- `run-heavy.sh cargo check --manifest-path … --workspace --all-targets` (own target dir `qa-artifacts/MP-3/target-dev`, log `qa-artifacts/MP-3/check.log`)
  - run 1: 4 type errors, all in ui/tabs.rs (the name's type) -> fixed
  - run 2: rc=0, 7 dead-code warnings (test hooks nobody used yet) -> used by three new unit tests
  - run 3, final code: `Finished dev profile [unoptimized] target(s) in 9.58s`, rc=0, no warning
- `rustfmt --edition 2024` on the changed Rust files.

## Design (keep)
- `View` derives Copy: it only has the mark `media: bool`; the state is `App.media: crate::media::Media`, tabs keyed by `Document::id()`.
- `media::open` gives the empty read-only `Backing::External` document and inserts the `Tab`; `add_doc` / `add_doc_at` set the mark through `media::holds`.
- Drawing starts the work (`media::ensure`, called by media_view): only the drawn tab reads or decodes. One worker per tab, two decodes at once (`Gate`). The worker thread blocks until `render_svg` returns, as MP-2 asks (the child dies with its starting thread). Program: `/proc/self/exe`. `svg_child_if_asked()` is the first call in `main`.
- In a terminal `cell_px` is (0, 0) and a cell counts as 1 x 2 pixels: one geometry for both frontends.
- Seam for MP-4B: the `Kind::Video` check in `ensure`, `media_view::video`, `handle_key` (returns false for a video, so Enter is free); "open as text" = do not call `media::open` for that path (`open_path`, `open_at_then`).

## Changed while checking the two files
- SVG without a size (0 x 0): the info line shows no size (`Shown.sized`), and the zoom keeps counting from the first drawing's size (it would have jumped with every sharper drawing).
- A file found unchanged kept the wrong "drawn at" box and stayed blurred after a zoom: `Job.before`.
- A file deleted while it loads: the late answer cleared the deleted mark. `checked` now drops that answer.
- An SVG was drawn a second time although the first drawing had the right size: `Tab::drawn_at`.
- Half blocks: a cell with only its lower half in the picture used the text colour above it; it now uses the lower half block.
- The size limits come from vr-media (`MAX_IMAGE_FILE`, `MAX_SVG_FILE`).
- Opening the file again from the explorer retries a tab that shows a failure and asks again about an outside link (`opened_again`); without it a "no" could only be undone with Reload.
- A drag ends when the window loses the focus.

## Failure cases
Tests marked MP-3T are for the agent that writes `media_tests.rs`.
- late answer after the file was deleted — test media.rs::a_file_deleted_while_it_loads_stays_marked_as_deleted
- memory budget, a closed tab, an animation step — test media.rs::hidden_tabs_give_their_pixels_back_and_a_closed_tab_leaves_nothing
- SVG without its own size — test media.rs::an_svg_without_a_size_shows_none_and_keeps_its_zoom_when_drawn_sharper
- pan and zoom limits, empty area — test media.rs::a_pan_stops_at_the_edges_of_the_picture, an_empty_area_and_the_largest_zoom_stay_in_range
- file changed or renamed while loading (`stale`, `same_path` in `apply`) — MP-3T
- decoder panic (`run`, `catch_unwind`) — MP-3T
- FIFO, folder, socket, sparse 10 GiB file (`read_media`) — MP-3T
- link down, then back (`Failure::NotConnected` keeps `load` set) — test media.rs::a_read_without_a_connection_is_tried_again_after_a_pause, a_link_that_stays_down_is_not_read_and_not_drawn_again_and_again; over a real link MP-3T
- outside link: yes, no, open again — MP-3T
- save, save as, reload, disk change on an SVG tab, both places — MP-3T
- a read that never returns (hung network folder): the tab stays on "Loading"; other tabs go on, as a read holds no decode turn. No test.
- sign-out / other user, double submit: n-a, no such state here.

## Readers
Every place that saves, reloads, recovers, restores or edits a document. "read" = seen in the code; no test has run.
| Place | Media tab now |
|---|---|
| file.rs `save_doc` (ctrl+s, save all, save on quit) | guarded: `media::refuse` first, Failed |
| file.rs `save_as`, `answer_save_as`, `answer_replace`, `save_as_doc`, `keep_mine` | guarded: refused before a dialog, a stat or a write |
| file.rs `prompt_external_change_with`, `prompt_deleted` | guarded: no question opens |
| place_jobs.rs `start_save`, `save_as_remote`, `save_as_confirmed` | guarded: refused before `to_bytes` or any job |
| place_jobs.rs `ask_change`, `open_change` | guarded: no question opens |
| file.rs `reload_doc` | guarded: `media::reload`, before `keep_discarded` and any document call |
| place_jobs.rs `reload_remote` | guarded: `media::reload`, `apply_fresh` not reached |
| place_jobs.rs `recheck_at` | guarded: `recheck_media` asks `seen` only for "is it still there"; no text read, `apply_fresh` not reached |
| app.rs `recheck`, `after_disk_check` | guarded: `media::recheck`; the second returns |
| place_jobs.rs `finish_open` | guarded: a late text answer never marks a media tab changed |
| changes.rs revert | goes through `reload_doc` (read) |
| search.rs replace in open tabs | read-only tab is skipped, its disk file too (read) |
| app.rs `editable_doc` (typing, paste, cut, undo, slash text commands, `/eol`) | None for read_only; `read_only_warning` shows our text |
| edit.rs `copy` | returns: the clipboard keeps its content |
| find.rs ctrl+f, ctrl+r, scope switch | act on the project (`media::no_text`) |
| recovery.rs `app_entries` | skipped explicitly |
| app.rs `keep_discarded`, quit, workspace switch, disconnect questions | modified documents only; a media tab never is (read) |
| session.rs `snapshot`, `restore_tabs` | path kept, a picture again; decodes when drawn (read) |
| explorer.rs rename / move | `media::renamed`: a new kind is read as that kind |
| git.rs `active_doc_in`, blame, line marks | None for a media tab; the branch label stays |
| nav.rs `goto_line` | "no file is open", no question (`no_text`) |
| ui/find_bar.rs `field_rows`, `hint`; find.rs `handle_key`, `paste` (File scope) | no rows over a picture, no key or paste taken; the box is back with the next text tab |
| find.rs `step`, `open_bar` (Find Next / Previous, Replace One) | "no file is open"; Replace All: `editable_doc` refuses |
| slash.rs `lang` (highlight as a language) | refused: "no file is open" |
| slash.rs `edit_text` (`/sort`, `/unique`, `/upper`, `/lower`, `/trim`, `/indent`, `/eol`) | `editable_doc` refuses with our text (read) |
| search.rs `preview_tab` | own reason `search.w_picture`, before the read-only one |
| search.rs `open_result` | `opened_again`, then the tab |
| search.rs `select_match`, `editor_mark`, `selection_seed`; edit.rs `select_all`, cursor keys; nav.rs `goto` from a path with a line | an empty selection in an empty text: nothing to see or change (read) |
| app.rs `dragging` (selection by mouse) | a release over a picture ends it |
| place_jobs.rs `files_changed` | `quiet` reaches `media::checked` |
| status_bar.rs `render_bar` | no position, line ending or encoding (read) |
| breadcrumbs, bookmarks, multi-cursor and encoding commands | not in this program (searched in the command registry and the slash list) |

## Decisions
- D1 (MP-3) A missing local file gives the old open error, not a tab; a server's file always gets the tab and its message. (confirmed)
- D2 (MP-3) `+`, `-` and the wheel use fixed steps from 10 to 1600 %, around the middle of the area. (confirmed)
- D3 (MP-3) A decode already running when its tab is hidden may finish; nothing new starts for a hidden tab. (confirmed)
- D4 (MP-3) A tab renamed to a name that is no picture keeps its picture until it is closed. (confirmed)
- D5 (MP-3) A server's change event asks only whether the file is there (`seen`); the tab reads it again when it is drawn, and an unchanged version is not decoded.
- D6 (MP-3) A media open waits behind a job on the same file (after `blocked`), not before it as the earlier plan here said: a tab never opens on a Save As target that is still being written.
- D7 (MP-3) File names in the tab strip and the status bar are made safe for every tab, not only media tabs (SEC-MP-15).

## Loose ends
- With one row of editor area nothing loads and the info line stays empty.
- Answers are picked up by the loop's 50 ms poll, like the other background jobs.
- A picture given back for memory cannot come back once its file is deleted; such tabs give theirs back last.
- When an outside-link answer arrives while another dialog is open, the question is not queued: the tab says to open the file again.

## Tests for the gate
- media.rs `media::testing`: the 5 geometry / size-text tests and the 3 named in `## Failure cases`. None has been run or seen red.
- Hooks for MP-3T: `media::testing::{decode_with, set_budget, started, working, frame, has_picture, kept_tabs, settle, image}`; `app_tests::test_app`, `explorer_tests::two_places`.
- Round 1: the 11 tests named in `## Fix round 1`, what each proves is written there.
- place_audit_tests.rs: new row `("media.rs", "guarded", 2)`.
- Existing tests that read what changed: i18n_tests, place_audit_tests, event_loop `step_reports_the_next_wake_from_the_poll_interval`.
- Snapshots: none expected to change (no existing test opens a picture; the name cleaning only alters control characters). Not confirmed by a run.

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| outside-folder question | place_jobs.rs | reused `ask_outside`, `DialogAction::OpenOutside` |
| deleted notice | remote/lifecycle.rs | reused `kept_notice` |
| colours in the theme's depth | theme.rs | reused `ColorDepth::color`, `to_rgb` |
| cut text to cells | ui/tabs.rs | reused `truncate` |
| safe names | ui/safe_text.rs | reused `sanitize` |
| absent server file | place_jobs.rs | reused `is_absent` |
| file size text | grep for size / bytes helpers | new `media::size_text`, nothing fits |
| words of a permission error | i18n/mod.rs | reused `doc_error` |
| "this tab has no text" | media.rs | reused `no_text` |

## Self-review
- Round 1: the whole diff of the round was read after the edits. Checked: every `load = true` with and without a pause, the borrow of the pause by `tick` and `ensure`, both callers of `checked`, every use of `active_doc` in the commands. Not done: nothing was seen on a screen.
- media.rs and media_view.rs were read in full against vr-media, vr-window's `picture.rs` and the plan's contract changes 1-8; the defects found are under `## Changed while checking the two files`.
- The diffs of find.rs, git.rs, recovery.rs, event_loop.rs, ui/mod.rs, editor_view.rs, status_bar.rs and tabs.rs were read after the edit.
- Not done: a second read of the final diff of place_jobs.rs, commands/file.rs, app.rs and window_frontend.rs, and the code-review checklist over the whole diff. The reviewer should look there first, at `open_at_then`, `recheck_media` and `set_pictures`.
- Nothing was seen on a screen: neither the window nor `--tui` was started.

## Fix round 1
Started 2026-12-22 12:36, code and tests complete 12:40. Findings 1-7 of review_MP-3.md; 8 goes to another task. No test has run (batch mode), so no red run: each line says what makes the test fail.

1. **Lost connection while the link counts as connected** — fixed. `Session::end` (vr-remote/src/session.rs) first sets its own state and fails the open and later calls, and only then calls the watchers that move `Remote::state()`, so a read does fail while the place still says Connected; a fast reconnect gives the same picture. `apply` no longer looks at the link: a `NotConnected` answer always keeps `load` and sets `Tab::retry_at` (2 s, `RETRY`). `ensure` reads nothing before that time, `tick` asks for one frame when it is over. A link that is still down then stops there (no repeated drawing) until the frame of `Reconnected`. This also covers an unexpected answer on a live link: one try every 2 s, only while the tab is shown. Reload and opening again do not wait.
   - media.rs::a_read_without_a_connection_is_tried_again_after_a_pause: fails when `load` follows the link state (no second read) or without the pause (`started` is 1 at once).
   - media.rs::a_link_that_stays_down_is_not_read_and_not_drawn_again_and_again: fails when `tick` only compares `retry_at` instead of taking it.
   - media.rs::reload_does_not_wait_for_the_pause_after_a_lost_connection: fails when `read_again` keeps `retry_at`.
2. **Permission error in English** — fixed. `Failure::Denied(path)`, worded when drawn through `i18n::doc_error` and `sanitize`, so it also follows a language switch.
   - media.rs::a_picture_without_permission_says_so_in_the_language_of_the_interface: fails with the English error text. Skips itself for root.
3. **Mouse release over a picture** — fixed. A release that ends no pan is left to the editor's own handler, which clears `app.dragging`. A release over a text tab now ends a pan begun over a picture.
   - media.rs::a_release_over_a_picture_ends_the_text_selection_begun_before_it: fails when `handle_mouse` takes every release inside the area.
4. **`quiet`** — fixed: `recheck_media` passes it to `media::checked(.., quiet)`; the tab is marked, the notice of the reconnect is the only one.
   - remote_file_tests.rs::remote_file_deleted_pictures_are_named_by_the_one_notice_of_a_reconnect: fails with two notices per name.
5. **Replace in Project on an SVG open as a picture** — fixed: own text `search.w_picture` in both languages, tested before `read_only`.
   - search_tests.rs::project_replace_leaves_an_svg_open_as_a_picture: fails with the "not UTF-8" reason; also checks that the file keeps its bytes.
6. **Go to Line, File-scope find box** — fixed with `media::no_text`. Go to Line and Find Next / Previous / Replace One say that no file is open. The File-scope box is not drawn over a picture, takes no key or paste there (the picture's own keys work at once) and is back with the next text tab. Found by the second search and fixed the same way: `/lang <id>` claimed that a picture is highlighted; the project box's hint offered a switch to a file it refuses.
   - dialog_tests.rs::goto_line_asks_nothing_over_a_picture, find_tests.rs::the_file_box_is_not_shown_over_a_picture, slash2_tests.rs::lang_of_a_file_is_refused_on_a_picture: each fails when its `no_text` check goes.
7. **Open server file from the search results** — fixed: `open_result` calls `media::opened_again` before `set_active`.
   - commands/search.rs::the_result_of_an_open_server_picture_that_failed_reads_it_again: fails without that call (no new read, no picture).

Check, after the last edit (`qa-artifacts/MP-3/check-r1.log`):
```
    Finished `dev` profile [unoptimized] target(s) in 15.10s
rc=0
```

### Handover (2026-12-22 12:41)
Context limit (COST-16) reached after the check. Done: findings 1-7, their tests, these notes. The output above is the check of the final code; no source file of this task was changed after it started.
Left: run `rule-checks.sh verdict-gate developer` on this file (not run yet), then replace the last line by `DONE MP-3`. If the output above shows an error in a file of `## Files`, fix it first and check again. The 11 new tests wait for the batch gate.

## New states (round 1)
`Tab::retry_at`, the pause before a read that found no connection is tried again.
- hidden tab: no frame is asked for; the next frame that shows it reads at once if the time is over.
- file changed, Reload, opened again: `read_again` drops the pause. Renamed to another kind: a new `Tab` without one.
- closed tab, quit: it goes with the `Tab`; no thread or timer behind it.
- link still down, or place gone, when the time is over: one frame, then nothing until the link reports again.
- picture shown before: it stays on screen during the pause.
- a read that never returns: no answer, so no pause; as before.

## Files
- crates/vr-ide/src/media.rs
- crates/vr-ide/src/ui/media_view.rs
- crates/vr-ide/src/lib.rs
- crates/vr-ide/src/main.rs
- crates/vr-ide/src/app.rs
- crates/vr-ide/src/place_jobs.rs
- crates/vr-ide/src/commands/file.rs
- crates/vr-ide/src/commands/explorer.rs
- crates/vr-ide/src/commands/edit.rs
- crates/vr-ide/src/commands/find.rs
- crates/vr-ide/src/git.rs
- crates/vr-ide/src/recovery.rs
- crates/vr-ide/src/event_loop.rs
- crates/vr-ide/src/window_frontend.rs
- crates/vr-ide/src/ui/mod.rs
- crates/vr-ide/src/ui/editor_view.rs
- crates/vr-ide/src/ui/tabs.rs
- crates/vr-ide/src/ui/status_bar.rs
- crates/vr-ide/src/i18n/en.toml
- crates/vr-ide/src/i18n/vi.toml
- crates/vr-ide/src/place_audit_tests.rs
- Round 1 also: crates/vr-ide/src/commands/nav.rs, commands/search.rs, commands/slash.rs, ui/find_bar.rs, search_tests.rs, find_tests.rs, dialog_tests.rs, slash2_tests.rs, remote_file_tests.rs

## Rule compliance
`pass` here means read in the code and compiled. No test has run, so every AC and SEC row still needs the batch gate and MP-3T.

| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | only the files under `## Files`; D7 is the one change outside media tabs |
| BASE-2 | pass | vr-media, `read_media` and `PixelBackend::set_pictures` used as in 02_plan-media.md, compiled |
| BASE-3 | pass | one or more tests per finding with what makes it fail, `## Fix round 1`; not run (batch mode) |
| BASE-4 | pass | `## Commands`, `## Fix round 1`, qa-artifacts/MP-3/check-r1.log |
| BASE-5 | pass | every check through run-heavy.sh |
| BASE-6 | pass | English comments in media.rs, media_view.rs and the wiring edits |
| BASE-9 | pass | SEC rows below |
| BASE-14 | pass | round 1: check as background task bzlykhzph, no wait loop |
| BASE-15 | pass | TaskStop on own task b8quh63ss only |
| BASE-16 | pass | `## Reuse`; `doc_error` in media.rs `message`, `no_text` in nav.rs, find.rs, find_bar.rs, slash.rs |
| BASE-19 | pass | this file, from the first run on |
| BASE-23 | pass | open routes: `open_path`, `open_at_then`, search.rs `open_result`; saves and reloads in `## Readers`; a lost connection retries, media.rs `apply` |
| BASE-32 | pass | D-MP-1, 3, 4, 5, 6, 9: normal tab, SVG as picture, half blocks, fit never enlarges (`scale`) |
| BASE-38 | pass | rustfmt named only changed files |
| BASE-47 | pass | `## Readers`, with the places missed before round 1 |
| BASE-54 | pass | CARGO_TARGET_DIR qa-artifacts/MP-3/target-dev |
| BASE-56 | pass | no setting or option added; round 1: one field and one constant for the retry |
| COST-1 | pass | run-heavy.sh for each check |
| COST-3 | pass | no polling |
| COST-5 | pass | nothing left running |
| COST-8 | pass | Edit tool and perl -pi only |
| COST-16 | pass | logs read filtered; handed over at the limit |
| COST-31 | pass | `## Failure cases`, `## New states (round 1)`, `## Self-review` |
| COST-37 | pass | sccache, CARGO_INCREMENTAL=0 |
| COST-38 | pass | only `check` was run |
| AC-1 | pass | `media::open` from `open_path` and `open_at_then`; `geometry`, `scale` |
| AC-2 | pass | window_frontend.rs `set_pictures`; media_view.rs `half_blocks` |
| AC-3 | pass | `media::info` |
| AC-4 | pass | `handle_key` (editor focus only), `handle_mouse` |
| AC-5 | pass | `media::tick`, `next_wake`, event_loop.rs `step` |
| AC-8 | pass | `read_failure`, `decode_failure`, `message`; work on worker threads |
| AC-9 | pass | `## Readers` |
| AC-10 | pass | images only: `Work::Read` through the place's `read_media`, `Out::Outside`; after a dropped link `Tab::retry_at` |
| AC-11 | pass | `recheck`, `recheck_media`, `checked`, `apply` |
| AC-13 | pass | `[media]` and `search.w_picture` in en.toml and vi.toml; permission error through `doc_error`; docs are MP-4's |
| SEC-1 | pass | SEC-MP-1: `read_media` with MAX_IMAGE_FILE / MAX_SVG_FILE |
| SEC-3 | pass | SEC-MP-3: `Gate`, `catch_unwind`, `give_back`, `ensure` only for the drawn tab |
| SEC-5 | pass | SEC-MP-5: first statement of `main` |
| SEC-13 | pass | SEC-MP-13: `## Readers` |
| SEC-14 | pass | SEC-MP-14: `reload_doc`, `reload_remote`, `recheck_at` branch before the document |
| SEC-15 | pass | SEC-MP-15: `sanitize` in media.rs (the permission error too), media_view.rs, tabs.rs `label`, status_bar.rs `render_bar` |
| USER-5 "own hotkey set, one key per command" | pass | `handle_key`: one key each for + - 0 1 and the arrows, editor focus only |
| USER-21 "never name the user's other projects, hosts, accounts or company" | pass | none in the code, texts or notes |
| USER-25 "plain everyday language" | pass | `[media]` texts, `search.w_picture` |
| REAL-3 | pass | picture centred, one dim info line on the last row, as the brief gives it |
| REAL-4 | pass | theme colours only: `theme.dim`, `theme.text`, `panel_bg` |
| REAL-6 | pass | one short line per state in `[media]` |
| REAL-7 | pass | only a GIF's own frames move |
| REAL-9 | pass | no picture: `message` in the middle; no size: left out of the info line |
| EASE-1 | pass | opens on one click like any file |
| EASE-4 | pass | a failure says why; opening again or Reload retries |

n-a: BASE-25, BASE-37, BASE-46, COST-10, COST-15, COST-26 (batch mode: tests, guard, snapshots and runtime evidence come at the gate; nothing was run here)
n-a: BASE-7, BASE-11, BASE-12, BASE-13, BASE-24, BASE-31 (no commit, index change, other repository, deletion or container)
n-a: BASE-8, BASE-17, BASE-28, COST-39 (no dependency, install, third-party change or process left by a command; vr-media came with MP-2)
n-a: BASE-10, COST-4, COST-9 (merged into other rules)
n-a: BASE-18 (no agent started)
n-a: BASE-20, BASE-26 (nothing removed or rewritten)
n-a: BASE-21, BASE-27, BASE-29, BASE-30, BASE-33, BASE-40, BASE-41, BASE-43, BASE-44, BASE-48 (no secret, shared data, browser, outside system, account or fake adapter)
n-a: BASE-22 (no secret, variable, table or route named)
n-a: BASE-34 (no step left blocked by a permission)
n-a: BASE-35, BASE-36, BASE-45, BASE-50, BASE-52 (leader's, or verifier's)
n-a: BASE-39, BASE-53 (no schema, no stored value with an expiry)
n-a: BASE-42 (no test settings)
n-a: BASE-49, BASE-51 (no program probed, no experiment on a project file)
n-a: BASE-55 (e2e of the window is MP-4's / qc's, per the plan)
n-a: COST-2, COST-6, COST-7, COST-11, COST-13, COST-17, COST-18, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-28, COST-30 (no test run, audit, browser, script, image or qc work here)
n-a: COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader's)
n-a: REAL-1, REAL-2, REAL-5, REAL-8, REAL-10, REAL-11, REAL-12, REAL-13 (USER-3: no UI spec, design source, icons, scrollbars or boxes; a file name is this tab's title)
n-a: EASE-2, EASE-3, EASE-5 (no UI spec; no action on a picture tab; the walk is qc's)

DONE MP-3
