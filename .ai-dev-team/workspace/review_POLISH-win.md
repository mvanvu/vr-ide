# Review POLISH-win (commit ca7fdd28)

Static review only (batch mode, no cargo). Tools used: Read, Bash (git/grep/sed), Write, Skill.

## Findings
None (no blocker, major or minor).

## Answers
1. No frozen picture found. The flag has one writer (`window_frontend.rs:474-476`) fed by `vr-window/src/app.rs:431`; `Occluded(false)` is followed by `about_to_wait` (`app.rs:508-517`) -> `event_loop::step` -> `media::tick`, which advances an overdue frame and sets `dirty` (`media.rs:1262-1275`) before the draw, then `next_wake` returns again (`media.rs:1283-1289`). A tab switch or a new decode while covered leaves `next_frame = None` (`media.rs:1153`); the `unseen` return (`media.rs:1262`) keeps it so, and the first visible turn sets it. No `Media::default()` reset or reassignment exists, so a workspace switch keeps the flag. No event at all: default `false` (`media.rs:159`). X11 remap after a covered window is unmapped sends a new VisibilityNotify (X protocol; winit selects VISIBILITY_CHANGE, `x11/window.rs:266`); this and a compositor started while covered were not tried on a machine.
2. Yes. Default is visible (`media.rs:156-159`). `--tui` uses `event_loop::run`, has no `Occluded` source, and never writes the flag, so it behaves as before.
3. Yes. `unseen` is read only after worker answers, launch results and the retry pause (`media.rs:1251-1261`), and in `media::next_wake`. `poll_interval` (`event_loop.rs:193-204`, `:373`) is unchanged, so terminals, git, notices and the rest of `App::tick` run as before; cursor blink is separate (`vr-window/src/app.rs:531-535`).
4. Right. `x11/event_processor.rs:871` sends `Occluded(state == VisibilityFullyObscured)`; there is no unmap handler; `event.rs:421` lists Android/Wayland/Windows/Orbital as unsupported; macOS `window_delegate.rs:351-352` sends `!visible` from the occlusion state. "Minimising included" (macOS) and the composited-X11 behaviour come from AppKit / X protocol, not from winit source (the notes say "not tried" for X11).
5. Yes, by reading. `media_tests.rs:1781-1784` reads only the `tabs_strip()` cells (`tab_bar`, `:801-806`), so the status bar cannot satisfy it; the label is cleaned at `ui/tabs.rs:54`, and without that the drawn cells cannot hold `^[`, `<U+202E>`, `^G`. Not run (no cargo).

## Files read
| File | Status |
|---|---|
| crates/vr-ide/src/media.rs (diff, tick, next_wake, visible/active) | read |
| crates/vr-ide/src/media_tests.rs (diff, helpers) | read |
| crates/vr-ide/src/window_frontend.rs (diff, step) | read |
| crates/vr-window/src/app.rs (diff, handler, window_event, about_to_wait) | read |
| crates/vr-ide/src/event_loop.rs (step, run, poll_interval) | read |
| winit-0.30.13: event.rs, x11/event_processor.rs, x11/window.rs, macos/window_delegate.rs | read |
| .ai-dev-team/workspace/04_dev_POLISH-win.md | read |
| 01_spec-media.md AC-5, decisions.md D-MP-9 | read |

## Rule check POLISH-win
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff is the flag, its handler, their tests and the N1 tab-bar assertion (media_tests.rs:1781-1784), named in the notes |
| BASE-3 | pass | by reading: media_tests.rs:1550 fails without the flag check (frame moves, wake set); :1580 gets a 20 ms wake without it; media.rs:1855 guards the order retry-before-unseen (media.rs:1258-1262); tab assertion per answer 5. Not run |
| BASE-6 | pass | new comments in English, at most 2 lines, no history |
| BASE-16 | pass | default method like `ime_input`; `animation`, `tab_bar`, `FakeFrontend`, `app_with`/`answer` reused |
| BASE-23 | pass | window path via `Occluded`; no `set_visible`/`set_minimized` in vr-window or a hide path found; `--tui` unaffected; unreported platforms are the accepted limit |
| BASE-32 | pass | D-MP-9: answers applied before the check (media.rs:1251-1256); no new decode path added |
| BASE-42 | pass | tests pass their own times (now + 60 s); media.rs:1865 relies only on under 2 s (RETRY) between adjacent statements |
| BASE-47 | pass | readers are `tick` and `next_wake` only (grep `window_unseen`); `next_wake` has one caller, event_loop.rs:374 |
| BASE-56 | pass | one bool, one default method, two checks |
| AC-5 | pass | hidden-tab path unchanged (media.rs:1253, :1287); covered window adds no frame wake (media.rs:1284) |

APPROVED POLISH-win
