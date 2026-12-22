CHANGES_REQUESTED MP-4B (round 0)

Scope: commit 8197096f, every file read at the commit. Nothing was built, run or seen on a screen. Counts: 0 blocker, 1 major, 4 minor. The product code has no major finding; the major one is a test that fails by calculation.

Skills loaded: `ai-dev-team:code-review-checklist`, `ai-dev-team:security-review-checklist`.

## Findings

[major] crates/vr-ide/src/media_video_tests.rs:265 — `a_cover_is_drawn_with_the_link_and_what_is_known_of_the_video` expects 10 rows, the code gives 11 (BASE-23)
Scenario: the screen is 100 x 30, without explorer and notices. `layout::compute` gives the editor 30 - 1 (tabs) - 1 (status) = 28 rows, the cover's area is 28 - 3 = 25 rows = 50 half blocks. The cover is 20 half blocks high, so `geometry` puts it at (50 - 20) / 2 = 15, an odd number. `cells` (ui/media_view.rs:81) gives rows 7 up to 18: 11 rows. `assert_eq!((cover.width, cover.height), (40, 10))` fails on every run and stops the batch gate. The drawing is right: the first and the last row are half filled.
Fix: expect `(40, 11)` and correct the comment at :261 (40 x 11 cells: it starts in the middle of a row). Do not change `cells`: a click on a half filled row belongs to the cover.

[minor] crates/vr-ide/src/media.rs:1550 — the second press of a double click that opened the tab can start the player (SEC-MP-9)
Scenario: the user double clicks a video in the file palette. The first press accepts the row (commands/palette.rs:342) and opens the tab. The next frame has no palette and already offers the link, also while it says "Loading…" (`playable` is true for `Body::Empty`), and the cover once it is made. The second press lands in the editor area; on the link or the cover it starts the player, which the user did not ask for. Enter has a guard for exactly this case (`held`), the mouse has none, and `Limiter` knows only earlier launches.
Reachability: needs the second press on the cover or the link row, and for the cover ffmpeg must be done in that time. The explorer stays in place, so a double click there is safe.
Fix: keep the time of `open` in the tab and ignore a mouse press on it for about 500 ms. Test: open, draw, press on the link at +200 ms -> nothing; at +1 s -> one launch.

[minor] crates/vr-ide/src/media_video_tests.rs:702 — the test does not show what its comment says: a quit that is still a question keeps the copies
Scenario: the fixture has no unsaved file, no running terminal and no entry in the connection registry (its place is inserted directly), so `quit_asking` sets `app.quit = true` without a question. The assertion after it would hold for any quit. That an unanswered quit keeps the copies is true by reading (only `exit_with` calls `shutdown`), but not tested.
Fix: open and edit a text file first, assert that a dialog is open and `!app.quit`, then the copies.

[minor] crates/vr-ide/src/media_video_tests.rs:711 — the exit test depends on two real time limits (BASE-42)
Scenario: `ended == 1` needs the cancelled worker to run within `END_WAIT` (500 ms), and the empty folder needs the removal thread within `EXIT_WAIT` (1 s). On a machine busy with the full parallel test run either can be missed and the test fails by chance. The tests of media_copy.rs raise `exit_wait` for this reason. Also :473 waits a fixed 100 ms for a wrong message: it cannot fail by chance, but a late wrong message passes unseen.
Fix: make both limits settable for tests (a field in `Media`, the existing `exit_wait` in `Store`) and give them `PATIENCE` here.

[minor] crates/vr-ide/src/media.rs:786 — a launch without read permission shows the system's English text (AC-13)
Scenario: a local video is shown, then loses its read permission; Enter gives `LaunchError::Failed(PermissionDenied)`, which becomes `Failure::Other`. With the interface in Vietnamese the translated sentence then ends in the system's own English text for the error. `run_video` (:899) already maps the same error to `Failure::Denied`, which is translated.
Fix: map `PermissionDenied` to `Failure::Denied` in the launch too (`start_player` knows the path).

## Looked at and right
- Exit: `media::shutdown` is reached from `exit_with` only: both frontends, quit, window SIGTERM / SIGINT (they ask through `app.quit` first), loop failure and reload (before `reload::finish`). A window that cannot start falls back to the terminal without it. No path to it can still be cancelled. Limits: 500 ms, then 1 s with the removal on its own thread. A worker takes its `children` count before it looks at `cancel`, so none slips through.
- Player: `play` has two callers, :1510 (Enter, not `held`) and :1553 (left press on `play_at`). Open, reload, hover, disk events and labelled or fast repeats do not reach it. The content check is inside `media_player::launch`, on the same `LocalPath` that goes to the opener.
- Child programs: closing, switching (`close_doc`) and a changed kind drop the `Job`, which sets `cancel`; `launch::run` kills the group and reaps it. The opener has its own group and no cancel after its start.
- Stale answers: job id, `stale` and path are checked in `apply`; a closed or replaced tab drops both job and launch; a closed store answers `Closed` and nobody is told.
- Hidden tabs: no `ensure`, no wake; a running cover may finish (D-MP-9). The UI thread never waits for the store's lock: only workers and the removal thread take it.
- Child without a thread: the waiter thread starts before the opener (links.rs `spawn_opener_on`).
- Not tested: a session restore with a video tab (named in the check of SEC-MP-9). By reading, restore has no call of `play`.

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/app.rs | read |
| crates/vr-ide/src/event_loop.rs | read |
| crates/vr-ide/src/i18n/en.toml | read |
| crates/vr-ide/src/i18n/vi.toml | read |
| crates/vr-ide/src/lib.rs | read |
| crates/vr-ide/src/main.rs | read |
| crates/vr-ide/src/media.rs | read |
| crates/vr-ide/src/media_video_tests.rs | read |
| crates/vr-ide/src/place_audit_tests.rs | read |
| crates/vr-ide/src/ui/media_view.rs | read |
| .ai-dev-team/capabilities.md | read |
| .ai-dev-team/workspace/04_dev_MP-4B.md | read |

## Rule check MP-4B
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | ten code files, all needed for cover, link and copy lifecycle; lib.rs has only the test module, place_audit_tests.rs one row |
| BASE-2 | pass | `video_cover`, `Store`, `launch`, `Limiter`, `read_media` used as in "Contract changes"; none of their files is in the commit |
| BASE-6 | pass | `rule-checks.sh comments MP-4B` run, added comments read: English, at most 3 lines, no history; the wrong comment at media_video_tests.rs:702 is a finding |
| BASE-7 | pass | English imperative message without attribution; the task's files plus its notes and the capabilities line |
| BASE-8 | pass | no manifest or lockfile in the commit |
| BASE-9 | pass | media.rs:895 regular file, :914 read limit, media_player.rs:59 content check before every start |
| BASE-16 | pass | geometry, half blocks, `retry_at`, `enter_ignored`, `Store`, `launch` reused; no second copy found |
| BASE-20 | pass | `media_view::video` and the two `Kind::Video` exits of MP-3 replaced, no user left |
| BASE-21 | pass | notes and capabilities line read: no secret |
| BASE-22 | pass | thread names `vr-media-*`, keys under `media.`, `testing::*_with` like their neighbours |
| BASE-23 | fail | the cover test at media_video_tests.rs:265 fails by calculation (major finding); Enter, link, cover, open, reload, disk event, close, switch and exit have tests |
| BASE-27 | pass | temp folders, `Store::at`, replaced covers and players; `Media::default` has a store without a folder |
| BASE-32 | pass | D-MP-1, 2, 4, 5, 8, 9, 11 kept; D1 to D6 of the notes do not contradict them |
| BASE-42 | fail | media_video_tests.rs:711 depends on 500 ms and 1 s of real time (minor finding) |
| BASE-47 | pass | own search for `Body`, `retry_at`, `handle_key`, `exit_with`, `play_at`: same readers as in the notes |
| BASE-56 | pass | no setting or option added; `start_with` and the hooks serve tests |
| AC-3 | pass | media.rs:1441 size, length, file size, unknown parts left out |
| AC-6 | pass | media.rs:1245 `play`, :1364 `launch_over`; link text in both languages; the look needs a built window |
| AC-7 | pass | media.rs:936 every cover error except a cancel gives name, size and link; no packaging file changed |
| AC-10 | pass | media.rs:914 limit, :922 copy, event_loop.rs:158 removal, media.rs:540 sweep |
| AC-12 | pass | media.rs:287 and :546 cancel; the opener is never ended |
| AC-13 | pass | four texts in both files; the raw system text at media.rs:786 is a minor finding; README and docs are MP-4C |
| SEC-8 | pass | (SEC-MP-8) `cancel` set on close, switch and quit; bounds are in vr-media |
| SEC-9 | pass | (SEC-MP-9) two callers of `play`, limiter, check on the launched file; the double click is a minor finding |
| SEC-12 | pass | (SEC-MP-12) `Store::get` before a new copy, removal on quit, window SIGTERM and loop failure, sweep on a thread; --tui SIGTERM is D-MP-11 |
| SEC-15 | pass | (SEC-MP-15) `name`, `video_lines`, both `From` impls and the spawn error of `play` sanitize; no tool output is shown |
| USER-5 | pass | Enter only; no second key |
| USER-13 | pass | copy or server, new cover, retry and pause are decided in code |
| USER-21 | pass | only `bob@devbox` and `example.com` |
| USER-25 | pass | the four new texts are short and plain in both languages |

CHANGES_REQUESTED MP-4B

## Re-check round 1
Scope: commit af16acbc, its three files read at the commit, plus the callers of `opened_again`, `open` and `set_active`. Nothing was built or run; "goes red" is reasoned from the code. Skills loaded: `ai-dev-team:code-review-checklist`, `ai-dev-team:security-review-checklist`. Counts: 0 blocker, 0 major, 2 minor (both new). All five findings of round 0 are fixed.

### Findings of round 0
| # | Result | Evidence |
|---|---|---|
| 1 cover size | fixed | media_video_tests.rs:298-302 expects 40 x 11. Editor 28 rows, cover area 25 rows = 50 half blocks, offset 15, `cells` (ui/media_view.rs) gives rows 7 to 17: 11. The drawing is unchanged |
| 2 double click | fixed for every open | media.rs:372 `just_opened`, asked at :1597 before the cover, the link and the SVG label. The ways that only uncover a video are new finding N1 |
| 3 quit that asks | fixed | media_video_tests.rs:810-818: edited note, dialog open, `!app.quit`, copy there, worker not ended |
| 4 real time limits | fixed | `end_wait` (media.rs:109, default :143) and `Store::exit_wait` are raised to 20 s by `local`, which `server` uses too; the 100 ms sleep is replaced by the end of the launch's thread (a thread-local sender), which comes after its last message |
| 5 English system text | fixed | media.rs:1376: `PermissionDenied` becomes `Failure::Denied`, translated and sanitized in `failure_text`. The check in `checked_url` is the one that fails, so the new test takes this path |

### The 400 ms window
- LOCAL, first open: from the time of the event that opened it (`app.now()` in `open`). Right.
- SSH: a video tab opens at once and reads later, so the time is the press too. An open that had to queue runs outside an event and takes the time at which the tab appears: right, since nothing could be pressed on it before.
- Open tab brought to the front: `App::open_path`, `place_jobs::open_form` and search call `opened_again` just before `set_active`. Yes to the outside-link question: `allow_outside`. Rename keeps the time. Session restore, recent files, links and the explorer end in `open_path`.
- Tab bar press: no guard, none needed (the second press stays on the bar).
- Longest time a deliberate click is ignored: 400 ms after the last open. Only an open sets the time, clocks do not run back, an ignored press does not reach the limiter.
- Accepted, not a finding: times are taken when an event is handled, so a window that hangs over 400 ms between the two presses misses the guard.
- Production limits unchanged: `END_WAIT` 500 ms (asserted in `local`), `EXIT_WAIT` 1 s (asserted media_copy.rs:481).

### New findings

[minor] crates/vr-ide/src/media.rs:1597 — a double click that only uncovers an open video still starts the player (BASE-23)
Scenario: the notes name the palette's "Next Tab" row, but the gap is wider: every press that closes something drawn over a video whose tab was opened earlier. Example: an edited file is closed, the user double clicks "Discard" in the question; `close_doc` shows the neighbouring video, the next frame has its cover in the middle of the window, where the buttons were, and the second press starts the player. The same for any command row of the palette while a video is the active tab.
Rating: minor. It takes a double click where one click is enough, only a file that passed the content check is opened, and nothing is lost.
Fix: keep one time in `App`/`Media`, set in `route_mouse` when a left press went to a dialog, picker, menu or the palette, and let `handle_mouse` ignore a press within `DOUBLE_CLICK` of it as well. About five lines in app.rs and media.rs. Test: video active, palette open, press on a command row, press on the cover at +200 ms -> nothing, at +1 s -> one launch.

[minor] crates/vr-ide/src/media_video_tests.rs:827 — the exit test does not reliably go red when the exit stops waiting for the worker (BASE-3)
Scenario: the notes say it fails when "the exit does not wait for the cancelled worker". The held cover looks at `cancel` every 1 ms and counts itself at once, and the assertion comes after the whole of `exit` (removal thread, recent files, remote, terminals, git). Without the loop in `shutdown` the count can be 1 by then, so the result is a race. The test in media.rs:1977 checks only the count of workers, not the wait.
Fix: let this test's cover sleep about 200 ms between seeing `cancel` and counting. It cannot make the test fail by chance, because the wait is 20 s there.

### Tests of the round
- `the_second_press_..._starts_no_player`: `opening` is true as soon as `play` runs, so +200 ms goes red without `meant`; round 2 goes red without the time in `opened_again`; +1 s goes red with a guard that never ends. All times are given ones; the pause of the limiter is over at each launch.
- `..._that_opened_an_svg_keeps_the_picture`: LOCAL opens the text within the press, so +200 ms goes red without `meant`.
- `a_video_that_lost_its_permission_...`: red without the mapping (the system's English text). As root it ends early and proves nothing.
- `the_exit_does_not_wait_...`: red with an unlimited wait (the worker then ends first); no time is measured.
- `a_missing_player_...`: a late message for status 0 is now seen. Status 3 still needs the opener's thread within the real 5 s of `PLAYER_STARTS`; it ends at once, accepted.

## Files read (round 1)
| File | State |
|---|---|
| crates/vr-ide/src/media.rs | read (diff and the functions it touches) |
| crates/vr-ide/src/media_copy.rs | read (diff, `remove_all`) |
| crates/vr-ide/src/media_video_tests.rs | read (diff and fixtures) |

## Rule check MP-4B
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | three files, each change belongs to one of the five findings; the SVG label had the same fault as the video's link |
| BASE-3 | fail | the reason given for `the_exit_ends_the_cover_...` does not hold reliably, media_video_tests.rs:827 (minor finding); the others do |
| BASE-6 | pass | added comments read: English, at most 3 lines, no history |
| BASE-9 | pass | media.rs:1376 maps only the kind of the error; the content check before each start is untouched |
| BASE-16 | pass | `folder_picker::DOUBLE_CLICK`, `Failure::Denied`, `Store::exit_wait` reused |
| BASE-23 | fail | every open has the guard; a press on a dialog or a palette command that uncovers an open video has not, media.rs:1597 (minor finding) |
| BASE-27 | pass | `local` keeps temp folders and `Store::at`; players, covers and decoders are replaced |
| BASE-32 | pass | D-MP-2, D-MP-9, D-MP-11 kept; D7 of the notes (400 ms) is the value the rest of vr-ide uses |
| BASE-42 | pass | no result depends on a short real time; 20 s only bounds a hang |
| BASE-47 | pass | own search: `opened` is read by `just_opened` only, `opened_again` has three callers, `end_wait` one reader, `exit_wait` one reader |
| BASE-56 | pass | no setting; both limits can be changed by tests only |
| AC-6 | pass | cover, link and Enter still reach `play`; a press after 400 ms works; the look needs a built window |
| AC-12 | pass | `shutdown` cancels as before, only the source of the limit changed; the opener is never ended |
| AC-13 | pass | the launch without read permission is translated in both languages (en.toml:591, vi.toml:587) |
| SEC-9 | pass | (SEC-MP-9) two callers of `play`, content check and limiter unchanged; no open, restore, reload or repeat launches; the uncovering double click is a real press, minor finding |
| SEC-12 | pass | (SEC-MP-12) removal at the exit unchanged, default 1 s |
| SEC-15 | pass | (SEC-MP-15) the new message goes through `sanitize` in `failure_text` |

APPROVED MP-4B
