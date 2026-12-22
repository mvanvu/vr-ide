# Review POLISH-vid (N3, N4)

Scope: commit 87f0b33e, `crates/` only. Read only: nothing was built or run; "goes red" is traced through the code. `qa-artifacts/POLISH-vid/check.log` shows `cargo check` finished. Skills loaded: `ai-dev-team:code-review-checklist`. Paths below are under `crates/vr-ide/src/`.

## Findings
None (0 blocker, 0 major, 0 minor).

Note, no action needed in code: the Reuse table of `04_dev_POLISH-vid.md` names the helper `cover_cancelled`; it is `testing::cancelled` (media.rs:1702).

## Answers
### 1. N3, the guard
- Window: yes. app.rs:2005-2007 stamps a left press; media.rs:1610-1612 ignores a press up to and including `DOUBLE_CLICK` later and obeys a later one. An ignored press on the video does not renew the stamp (`layout.terminal` is empty once the panel is hidden).
- `layout.terminal`: it is the rect of the last drawn frame, read before any handler acts (app.rs:2004). It is `Rect::default()` in every normal frame unless the panel is visible (ui/layout.rs:85, ui/mod.rs:87-111, filled only at layout.rs:133/164), and before the first frame. In full screen it is the terminal's whole area (ui/ssh_view.rs:38-44), so closing a full-screen terminal by its x is covered too.
- Terminal presses: unchanged. `overlay` is used only for the stamp (app.rs:2005); nothing returns on it, and `commands::terminal::handle_mouse` is reached as before (app.rs:2033).

### 2. N3 test (media_video_tests.rs:473-524, case "terminal")
- x of an ended shell: app.rs -> commands/terminal.rs `handle_mouse` -> `bar_hit` = `Close(Panel(0))` -> `close_tab_asking` -> `ask_close`: `!tab.running()` closes with no dialog -> `take_tab` leaves no tabs -> `hide`. The assert at line 509 checks both.
- Position: `ev.row == area.y` is the tab bar; `bar_hit` takes `column - area.x` against `tab_bar(app, layout.terminal.width)`, the same expression as the test's `panel.x + tabs[0].x + close`, `panel.y`.
- Red without the condition: yes. No other overlay is open, so no stamp is set; the video was opened before `now` = real time + 60 s, so `just_opened` is false; the press at +200 ms on the cover reaches `play`, which sets `launch`, and `!opening` fails.
- Later click: obeyed. The loop's shared tail presses the cover at `DOUBLE_CLICK` + 1 ms and expects one launch (lines 519-522).

### 3. N4 (media_video_tests.rs:886)
- Red on a cancel by the quit command: yes. The flag would read `Some(true)`; a dropped job or tab gives `None`. Both differ from `Some(false)`.
- Index: tab 0 is the video in both runs. `server()` is built fresh in each run, the video is opened first and the note second (`docs[1].is_modified()`, line 882).
- Job still there: yes. The held cover ends only on cancel or after `PATIENCE`, and `began` was received, so no answer exists to drop the job.

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/app.rs | read (diff, `handle_mouse_at`, `route_mouse`) |
| crates/vr-ide/src/media.rs | read (diff, `handle_mouse`, `just_opened`, `play`, `shutdown`, `Job`, `testing`) |
| crates/vr-ide/src/media_video_tests.rs | read (diff, fixtures, the two changed tests) |
| crates/vr-ide/src/commands/terminal.rs | read (`handle_mouse`, `bar_hit`, `ask_close`, `take_tab`, `hide`, `editor_mouse`, `close_by_id`) |
| crates/vr-ide/src/ui/layout.rs | read (`compute`, terminal placement) |
| crates/vr-ide/src/ui/mod.rs | read (`render_with` layout part) |
| crates/vr-ide/src/ui/ssh_view.rs | read (`render`) |
| crates/vr-ide/src/ui/terminal_view.rs | read (`tab_bar`, `render_bar`) |
| crates/vr-ide/src/terminal_tests.rs | read (`fake_tab`) |
| crates/vr-ide/src/commands/app.rs | read (`quit`, head of `quit_asking`) |

## Rule check POLISH-vid
| ID | Status | Evidence |
|---|---|---|
| BASE-1 | pass | diff holds the N3 condition, its comment and test case, and the N4 assert with its helper |
| BASE-3 | pass | answers 2 and 3 (traced, not run) |
| BASE-6 | pass | media.rs:123-124, 1701; media_video_tests.rs:473, 500: English, short, no history |
| BASE-16 | pass | `fake_tab`, `tab_bar`, `mouse_at` reused; no other reader of a job's cancel flag in `media::testing` as read |
| BASE-23 | pass | app.rs:1998-2004: dialog, SSH form, picker, menu, palette, notice, terminal panel (full screen included); an editor-strip tab's x is in the tab row, outside the cover's area |
| BASE-32 | pass | D-MP-2 and D-MP-11 code untouched |
| BASE-42 | pass | press times are given; the new assert reads a flag |
| BASE-47 | pass | `overlay_press` has one reader, media.rs:1610, for cover, link and SVG label; the label now also waits 400 ms after a panel press |
| BASE-56 | pass | one condition and a three-line test helper |
| AC-6 | pass | cover and link ignore a click for at most 400 ms; Enter does not read the stamp |
| AC-12 | pass | `shutdown` unchanged; the exit test still asserts the cover ended (line 894) |
| SEC-MP-9 | pass | the change only removes launches |

APPROVED POLISH-vid
