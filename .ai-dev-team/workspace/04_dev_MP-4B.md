# MP-4B Video cover + player link in the tab, copy store lifecycle

Status: fix round 1 done: compiled, formatted, self-reviewed. No test has been run (batch mode): the gate runs them.

Tools available: Bash, Read, Edit, Write, Skill, ToolSearch, Agent (not used), SubagentHandback. Skills: `ai-dev-team:implementation`; of `ui-ux-design` only `authentic-design.md` §5 and `ease-of-use.md` §3 were read.

## Progress
- 12:43 started from 4a30945c; read the brief, the inputs, media.rs, media_view.rs, media_player.rs, the exit path.
- 12:47 design settled, copies of the files to change kept in `qa-artifacts/MP-4B/before/`.
- after 12:47 all edits below made in one pass, then `media_video_tests.rs`.
- One `cargo check` was started before the last edit of `media_video_tests.rs` (a leftover call of a removed helper taken out).

- 12:57 second developer: line 19 set to `vr_core`, rustfmt on the three files, check 1: exit 0.
- 13:00 whole diff read against the spec and SEC-MP-8, 9, 12, 15; four fixes (`## Self-review`), check 2 started.
- 13:02 check 2: exit 0 (last edit 13:00:14, check from 13:00:27); notes closed.

## Design
All state stays in media.rs, next to the picture tab.
- `Media.videos: Videos { cover, store: Arc<Store>, children: Weak<()> }`, `children`, `player`, `limiter`, `launched` (channel), `play_at` (cells of the cover and the link in the last frame). The default store has no base folder, so no test can reach the real one; `media::start(app)` (called once in `main` after `App::load_workspace`) puts in `Store::new()` and sweeps on a thread. `start_with(app, Store)` is the same with a given store, for tests.
- Cover: `ensure` starts `Work::Video(Source)`. `Source::Local`: `open_regular` for the size, the file is not read. `Source::Server`: `read_media`, `Store::copy`. Then `videos.cover` with the fixed box 4096 x 4096, so a resize needs no new cover. Result `Out::Video { seen, size, cover }` becomes `Body::Picture` (the cover, drawn by the picture geometry) or `Body::NoCover(size)`. Any cover error except `Cancelled` is `NoCover`, not a failure.
- Covers do not take a turn of the picture gate: `vr_media::video_cover` has its own two turns, and pictures would wait up to 10 s behind videos.
- `Media.children` counts through a weak handle: only a worker about to start a program (SVG child, cover) holds it, so a slow read of a picture or a server file does not delay the exit.
- Player: `play` (only from Enter in `handle_key` and a left press in `handle_mouse`) asks the limiter, then a thread runs `start_player`: local file, or `Store::get`, or read + `copy`, then `media_player::launch`. It reports `Launched`; `launch_over` (from `tick`) shows the message. The same thread then waits for the opener's exit status: not zero within 5 s = "no player" message, later = ignored.
- Held Enter: `route_key` already knows an Enter that is no press of its own (`enter_ignored`: labelled repeat, or within 700 ms of the last Enter anywhere); it is passed to `media::handle_key` as `held`. So the held Enter that opened the tab from the explorer starts nothing.
- Exit: `media::shutdown` in `event_loop::exit_with` right after the recovery write: cancels every job and launch, waits at most 500 ms for running child programs (counted by `Media.children`, also for tabs closed just before), then `Store::remove_all`. This one place serves normal quit, the window's SIGTERM, loop failure and IDE reload (both frontends, before `reload::finish`), and it is reached only after `app.quit` or a failed loop.
- Layout (`ui/media_view.rs::video_lines`): cover, blank row, centred underlined link, info line. Without a cover: name, message if any, link in the middle. With too few rows the link stays. While a launch is on its way the link's row says "Opening…".

## Decisions
- D1 (MP-4B) Messages about a failed launch are notices, like a failed web link, not text in the tab: the tab keeps its cover.
- D2 (MP-4B) After a change on disk the cover is made again 2 s after the last change (`retry_at`), so a video still being written does not start ffmpeg per change. Reload does not wait.
- D3 (MP-4B) The link stays when the file is deleted or the server is not connected but the tab was loaded: a server video's copy still opens; a deleted local file says it no longer exists.
- D4 (MP-4B) A press while a newer version waits to be read reads the server again instead of opening the old copy; the old copy is used only without a connection.
- D5 (MP-4B) A local video that is a FIFO, socket or folder shows "cannot be shown as a picture" and has no link.
- D7 (MP-4B, round 1) The double click time is the existing `folder_picker::DOUBLE_CLICK` (400 ms, also the terminal's and the tab bar's value), not a second constant of about 500 ms.
- D6 (MP-4B) The key is named in the link's text: "Open in the player on this computer (Enter)".

## Limits
- `--tui`: vr-ide has no SIGTERM handler there, the process ends at once (as before, recovery included); the copies go with the sweep of the next start. The same for a lost X11 display (libX11 ends the process) and for `kill -9`. Decided: D-MP-11, no new signal handler.
- On a full disk a copy just handed to the opener can lose its room before the player opens it: only the exit status shows it, and the "no player" notice covers it.
- A local video has no version to compare: every reported change of the file makes its cover again, 2 s after the last one.
- A click during the first read of a server video reads it a second time.
- The double click guard counts from an open of the file and from a left press on a dialog, the SSH form, the folder picker, a menu, the palette (its "Next Tab" row too) or the notice. A press elsewhere that shows an open video (the tab bar, a terminal tab closed) has no guard: the pointer stays beside the cover.
- A server video is read again to find out whether it changed (as pictures are).

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| geometry, half blocks, window pixels | media.rs, ui/media_view.rs | reused, the cover is a one-frame `Shown` |
| copies, launch, pause | media_copy.rs, media_player.rs | used as they are |
| held Enter | app.rs | reused `enter_ignored` |
| pause before the next read | media.rs `retry_at` | reused for changes on disk |
| failure texts | media.rs `message` | split into `failure_text`, used by the tab and the notices |
| server fixture in tests | media_tests.rs (private, not mine), explorer_tests `two_places` (its link handle is private) | own small `server` in media_video_tests.rs |

## Failure cases
Tests in `media_video_tests.rs` unless named otherwise. None has been run (batch mode).
- stale answer after a change: test `a_cover_of_the_old_file_never_lands_after_a_change`
- a file written all the time: test `a_changed_video_gets_a_new_cover_once_it_is_no_longer_written`
- dropped or missing link: tests `a_server_video_opened_without_a_link_says_so`, `the_cover_and_the_player_of_a_server_video_use_one_private_copy`
- child left behind: tests `closing_the_tab_or_switching_the_workspace_ends_the_cover`, `the_exit_ends_the_cover_and_deletes_the_copies_whatever_ended_the_loop`
- unbounded or needless wait on the exit path: tests `the_exit_does_not_wait_for_a_worker_that_hangs`, media.rs `the_exit_waits_only_for_workers_that_may_run_a_program`
- repeated work per repaint, hidden tabs: tests `without_a_cover_the_tab_has_the_name_the_size_and_the_link` (same `started` after another frame), `thirty_open_videos_make_one_cover_and_start_no_player`
- double click, held key, a second press during a slow launch: tests `enter_and_a_press_on_the_link_or_the_cover_open_the_player_once_per_pause`, `nothing_but_a_press_starts_the_player`, `a_slow_launch_holds_neither_the_window_nor_a_second_player`
- tab closed during a launch: test media.rs `a_launch_of_a_closed_tab_starts_no_player`
- sign-out, other user: n-a, no accounts here

## New states
- `Tab::launch`: quit and close cancel it (no player after that); an error ends it with a notice; a second press is ignored; a launch that never returns keeps "Opening…" on that tab only, the rest goes on.
- `Body::NoCover`: Reload and a change read again; hidden: nothing runs; kept when the file is deleted or the link is down.
- `Tab::retry_at` after a change on disk: see D2; hidden tabs ask for no frame.
- `Media.launched`, sweep thread, opener thread: each ends with its work or with the process; the store is let go before the wait for the opener.

## Readers
| Changed value | Readers |
|---|---|
| `Body` (new `NoCover`) | `picture`, `loaded`, `playable`, `message`, `info`, `ensure`, `apply`, `tick`, `opened_again`, `checked`, `testing::has_picture` (seen) |
| `retry_at` | `ensure`, `tick`, `read_again`, `apply`, `checked` (seen) |
| `media::handle_key` (new argument) | app.rs `route_key` only |
| wheel and drag | a video returns before them: no zoom, no pan |
| `event_loop::exit_with` | main.rs (both frontends), git_tests, window_frontend_tests, event_loop tests: an app without media tabs waits for nothing |
| place audit | new row `("media.rs", "local", 1)` |
| `Tab::opened` (round 1, new) | written by `open`, `opened_again`, `allow_outside`, `renamed` (kept); read by `just_opened`, which only `handle_mouse` calls (`grep -n "opened" media.rs`) |
| `opened_again` (round 1: also sets the time) | `App::open_path` app.rs:934, `place_jobs::open_form` :557, `commands/search.rs`:1299: each just before `set_active` |
| `Media.end_wait` (round 1, new) | `shutdown`; set by `testing::set_end_wait` only |
| `Store.exit_wait` (round 1: `pub(crate)`) | `Store::remove_all`; set by tests only |
| `Failure::Denied` (round 1: also from a launch) | `failure_text`, called by `message` and `launch_over` |

## Tests for the gate
Each is reasoned, not seen red.
- `a_cover_is_drawn_...`: fails without the cover path, the length in the info line or the rows kept for the link.
- `without_a_cover_...`: fails when a cover error becomes `Body::Failed` or when a frame starts work again.
- `a_name_with_control_characters_...`: fails without `sanitize` in the tab or the notice.
- `a_tab_in_few_rows_keeps_the_link`: fails when the first lines stay instead of the last.
- `enter_and_a_press_...`: fails without the limiter, or when other mouse events reach `play`.
- `nothing_but_a_press_...`: fails without `held`, or when opening, reload or a disk event launches.
- `a_file_that_is_no_video_...`: fails when the launch skips the content check.
- `a_missing_player_is_told_...`: fails when the exit status is dropped, or when status 0 is told.
- `a_slow_launch_...`: fails when the launch runs on the UI thread or `launch.is_some()` is not asked.
- `a_changed_video_...`: fails without the pause in `checked`.
- `a_cover_of_the_old_file_...`: fails without `stale`.
- `a_deleted_video_...`: fails when the cover goes or the launch error has no text.
- `the_cover_and_the_player_of_a_server_video_...`: fails when the server path is used, a second copy is made, or the copy is not used offline.
- `a_copy_that_is_gone_...`: fails without the new read, or when the old version is played.
- `a_server_video_over_the_limit_...`, `a_server_video_opened_without_a_link_...`: fail when a read error is taken for "no cover".
- `closing_the_tab_...`: fails without the cancel in `Job::drop`.
- `the_exit_ends_the_cover_...`: fails without `media::shutdown` in `exit_with`, or when it does not wait for the worker (`## Quick pass 1`).
- `the_exit_does_not_wait_...`: fails with a wait without a limit (the worker would have ended by then).
- `the_second_press_of_a_double_click_that_opened_the_tab_...`, `..._that_opened_an_svg_...`, `a_video_that_lost_its_permission_...`: see `## Fix round 1`.
- `the_start_deletes_...`: fails without the sweep in `start_with`.
- `thirty_open_videos_...`: fails when hidden tabs work.
- media.rs `the_exit_waits_only_for_workers_that_may_run_a_program`: fails when every worker holds `children`, or when the SVG child does not.
- media.rs `a_launch_of_a_closed_tab_starts_no_player`, `lengths_read_like_a_player`.

## Commands
- Warm start: `cp -a` of MP-3's `target-dev` with a trailing `&` was denied by the guard (BASE-14); done as a background task instead.
- `rustfmt --edition 2024` on media.rs, media_video_tests.rs, ui/media_view.rs; `--check` afterwards: exit 0.
- Check 1, `run-heavy.sh cargo check -p vr-ide --all-targets`, `qa-artifacts/MP-4B/check-1.log`: exit 0, no error, no warning. `media_tests.rs` (MP-3T) compiled as it is, nothing changed in it.
- Check 2 after the last edit, `qa-artifacts/MP-4B/check.log`:
```
start 13:00:27
    Checking vr-ide v0.3.1
    Finished `dev` profile [unoptimized] target(s) in 9.40s
rc=0 13:02:30
```
- One check between the two was stopped by its own task ID: a test was added while it waited.

## Self-review
The whole diff was read once against AC-3, 6, 7, 10, 12, 13 and SEC-MP-8, 9, 12, 15. Fixed:
1. `media.rs` `Videos.children` was a strong clone, so every worker counted for its whole life and a slow server read delayed each exit by 500 ms. Now weak, taken only by a worker that may start a program; new test.
2. `media.rs` `play`: the launch thread kept the copy store until the user closed the player. The store now goes before that wait.
3. `media.rs` `play`: the system text of a thread that cannot start was not sanitized (SEC-MP-15).
4. `media_video_tests.rs` `the_start_deletes_...`: the leftover folder had no lock file, and the sweep keeps such a folder when it is not empty (04_dev_MP-4A D7), so the test would have failed. It has one now.

Round 1, the diff against `before-r1/` read once:
1. The guard counts from `opened_again` and `allow_outside` too: a double click can also bring an open but hidden video to the front, or answer the question about a link that leads outside.
2. An ignored press does not reach the limiter, so a deliberate click right after 400 ms still opens the player.
3. The existing mouse test presses 500 ms after a time taken once the tab was open: over the 400 ms, so its "within the pause" step is still the limiter's.
4. The child count, the reaping and the stale checks are untouched by the round.

First round, looked at and right: the borrows in `video_lines` and `play` (compile); `cells` stays inside its area; the marker comment is still right above `f.metadata()`; `play_at` is cleared per frame and read only while the video is the shown tab; the watcher passes on no access events (`vr-core/src/watch.rs:375`), so ffmpeg reading a file does not start the next cover; the 2 s pause needs no wake of its own (the loop's normal poll) and hidden tabs ask for none; a workspace switch keeps the app and its store.

## Fix round 1
Nothing was run (batch mode): "fails when" is reasoned from the code. Copies of the files before the round: `qa-artifacts/MP-4B/before-r1/`.

| # | Result | Change | Test | Fails when |
|---|---|---|---|---|
| 1 | fixed | media_video_tests.rs: expected size 40 x 11 and the comment say what is drawn (20 half blocks centred in 50 start at half block 15); drawing unchanged | `a_cover_is_drawn_with_the_link_and_what_is_known_of_the_video` | the cover's cells leave out a half filled row (10 rows) |
| 2 | fixed | media.rs: `Tab::opened`, set by `open`, `opened_again` and `allow_outside` from the event's time; `handle_mouse` ignores a left press up to `DOUBLE_CLICK` (400 ms) after it, on a video's cover and link and on an SVG's "Open as Text" label. The SVG label had the same fault | `the_second_press_of_a_double_click_that_opened_the_tab_starts_no_player` (LOCAL and SSH, first and second open, through a press in the palette, at +200 ms and +1 s of a given time), `the_second_press_of_a_double_click_that_opened_an_svg_keeps_the_picture` | without `meant` in `handle_mouse` (+200 ms launches or opens the text); without the time in `opened_again` (second round launches); when the guard never ends (+1 s does nothing) |
| 3 | fixed | test only: an edited text file is open, so the quit asks; the dialog, `!app.quit`, the copy and the still running worker are asserted | `the_exit_ends_the_cover_and_deletes_the_copies_whatever_ended_the_loop` | the quit command itself ends the workers or deletes the copies, or no question opens |
| 4 | fixed | `Media.end_wait` (default `END_WAIT`, 500 ms) and `Store.exit_wait` (default 1 s) can be set by tests; the fixture `local` sets both to `PATIENCE` and asserts the real 500 ms (media_copy.rs already asserts the 1 s). The 100 ms sleep is gone: the test waits until the launch's thread has ended, then takes its messages | `the_exit_ends_the_cover_...`, `the_exit_does_not_wait_for_a_worker_that_hangs` (limit 1 ms, asserts that the worker is still held instead of measuring time), `a_missing_player_is_told_and_one_that_ran_is_not` | the exit does not wait for the cancelled worker; it waits without a limit; exit status 0 is told as a missing player, however late |
| 5 | fixed | media.rs `start_player`: `PermissionDenied` becomes `Failure::Denied` with the file's path, as in `run_video` (there and not in `From<LaunchError>`, which does not know the path) | `a_video_that_lost_its_permission_says_so_in_the_language_of_the_interface` | the system's English text is in the Vietnamese message |

Left as it is: the two "missing player" cases still need the opener's exit within the real `PLAYER_STARTS` (5 s) of its start; the test's opener ends at once.
For the other developer: a test that presses the "Open as Text" label must do so more than 400 ms after the open (`handle_mouse_at` with a later time).

New states: none beyond the time in `Tab`; it holds no resource and goes with the tab. An event time before `opened` counts as just opened.

Check after the last edit, `qa-artifacts/MP-4B/check-r1.log`:
```
start 13:21:34
    Checking vr-ide v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 16.65s
rc=0 13:26:06
```
Last edit of a source file 13:21:11. No error, no warning. `rustfmt --check` on the three files: exit 0.

## Quick pass 1
Nothing was run but the compile check (batch mode): "fails when" is reasoned from the code. Copies of the files before the pass: `qa-artifacts/MP-4B/before-qp1/`.

| # | Result | Change | Test | Fails when |
|---|---|---|---|---|
| N1 | fixed | `Media::overlay_press`, set at one place in `App::route_mouse` when a left press comes while a dialog, the SSH form, the folder picker, a menu or the palette is open, or lands on the notice; `media::handle_mouse` ignores a press up to `DOUBLE_CLICK` after it on a video's cover and link and on an SVG's label | `the_second_press_of_a_double_click_that_uncovered_the_tab_starts_no_player` ("Next Tab" row; "Discard" of an edited file), given times: +200 ms nothing, `DOUBLE_CLICK` + 1 ms one launch | the time is not set or not asked (+200 ms launches); the guard lasts longer than the double click time (the last press launches nothing) |
| N2 | fixed | test only: a held cover goes on for 200 ms after `cancel` and counts its end only while the file is still there. An exit that does not wait deletes the server video's copy right after the cancel | `the_exit_ends_the_cover_and_deletes_the_copies_whatever_ended_the_loop` | `shutdown` has no wait: the copy is gone when the cover ends, so the count stays 0 |

N2, no pure event: a worker cannot see that the exit is waiting for it, so a sleep stays. It cannot fail the test by chance: the wait is 20 s there.
The SVG label uses the same check and has no test of its own for this route. `press_in_palette` and the new test share the helper `press_row`.
New states: none beyond the time; it holds no resource and only a later press reads it.

Check after the last edit, `qa-artifacts/MP-4B/check-qp1.log`:
```
start 13:46:31
    Checking vr-ide v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-ide)
    Finished `dev` profile [unoptimized] target(s) in 13.37s
rc=0 13:46:45
```
A first check showed that the N2 edit was missing (unused import); it was put in and the check repeated.

## Files
- Round 1: `media.rs`, `media_video_tests.rs`, `media_copy.rs` (visibility of `exit_wait`), all in `crates/vr-ide/src/`
- `crates/vr-ide/src/media.rs`, `crates/vr-ide/src/ui/media_view.rs`, `crates/vr-ide/src/media_video_tests.rs` (new)
- `crates/vr-ide/src/app.rs`, `event_loop.rs`, `main.rs`, `lib.rs` (2 lines), `place_audit_tests.rs` (1 row), `i18n/en.toml`, `i18n/vi.toml` (4 texts)

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | `## Files`: only files of the board row, plus the capabilities line |
| BASE-2 | pass | media_player.rs, links.rs, vr-media not changed; media_copy.rs in round 1 only the visibility of `exit_wait`; `qa-artifacts/MP-4B/check-r1.log` exit 0 |
| BASE-3 | pass | `## Tests for the gate`, `## Fix round 1`: each test with what makes it fail; reasoned, batch mode; quick pass 1: the exit test and the uncovered tab test |
| BASE-4 | pass | `## Fix round 1`, check output |
| BASE-5 | pass | every cargo command went through `run-heavy.sh` (`## Commands`) |
| BASE-6 | pass | `rule-checks.sh comments MP-4B`: no line of this task tagged `history`, `names-next-line` or `long-block` |
| BASE-7 | pass | no commit made |
| BASE-9 | pass | `crates/vr-ide/src/media.rs` `run_video` (regular file, read limit), `media_player::launch` checks the content before each start |
| BASE-11 | pass | no stash, checkout, restore or reset |
| BASE-14 | pass | checks ran as background tasks, no wait loop |
| BASE-15 | pass | only the own waiting check was stopped, by its task ID |
| BASE-16 | pass | `## Reuse`; one line added to `.ai-dev-team/capabilities.md`; round 1: `DOUBLE_CLICK`, `Failure::Denied` reused |
| BASE-18 | pass | no agent started |
| BASE-19 | pass | `## Progress` |
| BASE-23 | pass | `## Failure cases`; Enter, link, cover: `enter_and_a_press_...`; open, reload, disk event: `nothing_but_a_press_...`; quit and loop failure: `the_exit_ends_the_cover_...`; both frontends end in `event_loop.rs` `exit_with`; round 1: palette, LOCAL and SSH, first and second open: `the_second_press_of_a_double_click_...`; explorer, link and search end in `media::open` or `opened_again`; quick pass 1: dialog, SSH form, folder picker, menu, palette and notice in `App::route_mouse` |
| BASE-24 | pass | no index or history command |
| BASE-27 | pass | `media_video_tests.rs` `local`: temp folders, `Store::at`; `Media::default` has a store without a folder; players and covers replaced |
| BASE-32 | pass | D-MP-1, 2, 4, 5, 8, 9, 11 kept; `## Decisions`, `## Limits` |
| BASE-42 | pass | round 1: `local` in `media_video_tests.rs` raises `exit_wait` and `end_wait`; no fixed sleep decides a result; the 20 s `PATIENCE` only bounds a hang |
| BASE-38 | pass | rustfmt on own files only; round 1: media.rs, media_copy.rs, media_video_tests.rs |
| BASE-47 | pass | `## Readers` |
| BASE-51 | pass | `qa-artifacts/MP-4B/before/` and `before-r1/` hold the files as they were; no mutation or debug line was made |
| BASE-54 | pass | build output and logs only in `qa-artifacts/MP-4B/` |
| BASE-56 | pass | no option or setting added; `start_with` and the `testing` hooks serve the tests |
| COST-1 | pass | `run-heavy.sh cargo check` only |
| COST-2 | pass | no test, build or clippy run |
| COST-3 | pass | no sleep or polling; the end of a check was announced |
| COST-5 | pass | every background task ended; nothing left running |
| COST-8 | pass | batched reads, edits in one pass |
| COST-16 | pass | check output in `qa-artifacts/MP-4B/check-r1.log` |
| COST-31 | pass | `## Failure cases`, `## New states`, `## Self-review` |
| COST-37 | pass | `RUSTC_WRAPPER=sccache`, warm `target-dev` |
| COST-38 | pass | last check after the final edit; `## Tests for the gate` |
| COST-39 | pass | no test starts a program: covers, players and openers are closures and threads that end with their channel or time limit |
| AC-3 | pass | `media.rs` `info`; test `a_cover_is_drawn_...`; runtime: pending gate |
| AC-6 | pass | `media.rs` `play`, `handle_key`, `handle_mouse`; tests `enter_and_a_press_...`, `a_missing_player_...`; runtime: pending gate |
| AC-7 | pass | `media.rs` `run_video` gives `cover: None` on every error; test `without_a_cover_...`; no packaging file changed; runtime: pending gate |
| AC-10 | pass | tests `the_cover_and_the_player_of_a_server_video_...`, `a_server_video_over_the_limit_...`, `the_exit_ends_...`, `the_start_deletes_...`; runtime: pending gate |
| AC-12 | pass | `Drop for Job`, `media::shutdown`; test `closing_the_tab_...`; the player's opener is never cancelled; runtime: pending gate |
| AC-13 | pass | four texts in `i18n/en.toml:780` and `i18n/vi.toml:776`; README and docs are MP-4C; round 1: a launch without read permission gives the translated text, `start_player`, test `a_video_that_lost_its_permission_...` (pending gate) |
| SEC-8 | pass | bounds and the two turns are in `vr_media::video_cover`; `media.rs` sets `cancel` on close, switch and quit; tests `closing_the_tab_...`, `the_exit_ends_...` (pending gate) |
| SEC-9 | pass | `play` is called from `handle_key` and `handle_mouse` only (`grep -n "play(app" media.rs`: 2 calls); limiter and content check; tests `nothing_but_a_press_...`, `a_file_that_is_no_video_...` (pending gate); round 1: `just_opened` in `handle_mouse`, test `the_second_press_of_a_double_click_...` (pending gate) |
| SEC-12 | pass | `event_loop.rs` `exit_with` calls `media::shutdown`; `main.rs:168` starts the sweep; tests `the_exit_ends_...`, `the_start_deletes_...` (pending gate); `--tui` SIGTERM: D-MP-11 |
| SEC-15 | pass | `name`, `video_lines`, `From<CopyError>`, `From<LaunchError>` and `play` sanitize; test `a_name_with_control_characters_...` (pending gate) |

n-a: BASE-8 (no new dependency) · BASE-10 (merged into COST-26) · BASE-12, BASE-13 (nothing outside the repo, nothing untracked deleted) · BASE-17, BASE-22 (no toolchain change, no new config or key name) · BASE-20 (nothing removed) · BASE-21 (no secrets)
n-a: BASE-25 (batch mode: the brief forbids clippy here, the guard runs at the gate) · BASE-26, BASE-28, BASE-36, BASE-39 (no rewrite, third-party code, app scope or schema) · BASE-29, BASE-30, BASE-31, BASE-33, BASE-40, BASE-41, BASE-43 (no browser, shared data, container, other environment, outward write, credential or access rule)
n-a: BASE-34 (no step refused to the second developer) · BASE-35, BASE-45, BASE-52 (leader records) · BASE-37, BASE-46, BASE-48 (no runtime defect, runtime evidence or machine state reported) · BASE-44, BASE-53, BASE-55 (no fake backend, stored server value or web screen) · BASE-49 (no program probed) · BASE-50 (developer, not verifier)
n-a: COST-4, COST-9 (merged) · COST-6, COST-7, COST-13 (no audit, page read or script kept) · COST-10, COST-11, COST-15, COST-18, COST-26, COST-28 (no test run in batch mode, no goldens)
n-a: COST-12, COST-14, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules) · COST-17, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-30 (no images, sweep, re-check, long run, load or review)

DONE MP-4B
