# POLISH-win no animation while the window is minimised or covered
## Progress
- 13:27 started, read the findings
- 13:28 read winit 0.30.13, app.rs, window_frontend.rs, media.rs; failure cases below, coding starts

## Failure cases
- the window stays frozen after it is shown again: test media_tests.rs::a_window_nobody_sees_moves_no_animation_until_it_is_seen_again
- another timer stops while hidden: test media_tests.rs::a_window_nobody_sees_keeps_its_other_timers
- a dropped read of a server file is not tried again while hidden: test media.rs::a_read_is_tried_again_also_while_nobody_sees_the_window
- a system that never sends the event: same first test, its first assertion (visible by default)
- a decode that ends while hidden: n-a, answers are taken before the check in `tick` (D-MP-9), the animation starts at the first visible turn

## What was done
- Files changed: crates/vr-window/src/app.rs, crates/vr-ide/src/window_frontend.rs, crates/vr-ide/src/media.rs, crates/vr-ide/src/media_tests.rs
- `WindowEvent::Occluded` -> `WindowHandler::occluded` (default: nothing) -> `app.media.window_unseen` (default false). While it is set `next_wake` is `None` and `tick` moves no frame; worker answers and the retry pause still run.
- Shown again: the event itself wakes the loop, the due frame is drawn in that same turn; the canvas keeps the last picture meanwhile.
- media_tests.rs, finding N1: the tab bar's own cells must hold the cleaned name.

## winit 0.30.13, read in its source
- X11: event_processor.rs:871 sends `Occluded(state == VisibilityFullyObscured)` on VisibilityNotify and nothing on unmap. So a fully covered window is reported when no compositor redirects it; minimising alone is not reported, nor is a cover on a composited desktop (from the X protocol, not tried on a machine).
- Wayland and Windows: never sent (event.rs:421 "Unsupported"). macOS: sent from the occlusion state, minimising included.
- Limit: on Wayland, Windows and composited X11 a minimised window animates as today. This follows the brief ("a platform that never sends the event behaves as today").

## Reuse
| Needed | Looked in | Result |
|---|---|---|
| a way from a window event to the app | app.rs `WindowHandler::ime_input` | same pattern, a default method |
| test animation, tab bar cells, fake frontend | media_tests.rs, frontend tests | `animation`, `tab_bar`, `FakeFrontend` reused |

## Readers
- `next_wake` (media): event_loop.rs:374 is the only caller, `min` with `poll_interval`, `None` counts as no wish: no change needed. Both frontends go through it: window_frontend.rs `Step`, event_loop.rs:389 (--tui).
- `window_unseen`: written only by `WindowApp::occluded`, read by `tick` and `next_wake`. --tui never sets it.

## Self-review
Whole diff of the four files read once: nothing beyond the two items; no history in comments; lib.rs has another developer's change and was not touched.
The one line in vr-window that hands the event on has no unit test: `window_event` needs a live window and an `ActiveEventLoop`, neither can be made in a test (as for `CloseRequested`).

## Tests for the gate
- media_tests::a_window_nobody_sees_moves_no_animation_until_it_is_seen_again: visible by default; hidden no wake, no frame, no redraw; shown again moves at once and goes on (through `WindowApp`)
- media_tests::a_window_nobody_sees_keeps_its_other_timers: the step still asks for the poll interval
- media::tests::a_read_is_tried_again_also_while_nobody_sees_the_window: the retry pause ends while hidden
- media_tests::control_and_direction_characters_of_a_name_never_reach_the_screen: red without `sanitize` in ui/tabs.rs
- Not run yet (batch mode).

## Commands
- `rustfmt --edition 2024 --check` on the four files: no difference
- `run-heavy.sh cargo check --workspace --all-targets` (qa-artifacts/POLISH-win/check.log), ended 13:36, after the last edit:
        Checking vr-git v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-git)
        Checking vr-core v0.3.1 (/home/vu-dev/DEV/vr-ide/crates/vr-core)
        Finished `dev` profile [unoptimized] target(s) in 12.13s
    exit 0
- Nothing left running.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-1 | pass | git diff: media.rs, media_tests.rs, window_frontend.rs, vr-window/src/app.rs only |
| BASE-3 | pass | section Tests for the gate; written with the code, not run (batch mode); the vr-window line is named in Self-review |
| BASE-4 | pass | section Commands, check.log |
| BASE-5 | pass | check ran through run-heavy.sh |
| BASE-6 | pass | git diff: at most 3 lines, no history |
| BASE-14 | pass | check ran as a background task, no polling |
| BASE-16 | pass | section Reuse |
| BASE-19 | pass | section Progress |
| BASE-23 | pass | section Readers: window and --tui |
| BASE-24 | pass | only git diff and git status were run |
| BASE-27 | pass | tests use temp folders and fake frontends |
| BASE-32 | pass | D-MP-9: media.rs `tick` takes answers before the check |
| BASE-38 | pass | rustfmt on the four files only |
| BASE-42 | pass | tests give their own times, no sleep |
| BASE-47 | pass | section Readers |
| BASE-54 | pass | target dir named by the brief, log in qa-artifacts/POLISH-win |
| BASE-56 | pass | one flag, one default method |
| COST-1 | pass | the only heavy command went through run-heavy.sh |
| COST-5 | pass | background check ended, nothing else started |
| COST-31 | pass | sections Failure cases and Self-review |
| COST-38 | pass | check after the last edit, check.log |
| AC-5 | pass | a_window_nobody_sees_moves_no_animation_until_it_is_seen_again and a_hidden_animation_neither_moves_nor_wakes_the_loop; run at the gate |
| USER-13 "Every decision code can make deterministically is made by vr-ide code." | pass | media.rs `tick` and `next_wake` decide from the flag |
| USER-21 "code, comments, tests never name the user's other projects, customers, hosts, accounts or company." | pass | git diff holds no such name |

n-a: BASE-2, BASE-9, BASE-39, BASE-43, BASE-53 (no contract, input, schema, access or stored value)
n-a: BASE-7, BASE-11, BASE-12, BASE-13, BASE-15, BASE-17, BASE-18, BASE-31, BASE-40, BASE-41 (no commit, foreign write, delete, stop, install, agent, container or account)
n-a: BASE-8 (no dependency change) · BASE-10 (merged into COST-26) · BASE-20 (nothing removed) · BASE-21 (no secret in output) · BASE-22, BASE-26, BASE-28, BASE-29, BASE-30, BASE-33 (no config name, rewrite, third-party change, browser or other system)
n-a: BASE-25 (batch mode: the gate runs it) · BASE-34 (no step denied) · BASE-35, BASE-36, BASE-37, BASE-44, BASE-45, BASE-46, BASE-48, BASE-49, BASE-50, BASE-52, BASE-55 (leader, qc or browser app rules) · BASE-51 (no experiment)
n-a: COST-2, COST-3, COST-4, COST-6, COST-7, COST-8, COST-9, COST-10, COST-11, COST-13, COST-14, COST-15, COST-16, COST-17, COST-18, COST-19, COST-20, COST-21, COST-23, COST-24, COST-25, COST-26, COST-28, COST-30, COST-37, COST-39 (one compile check, no test, e2e, browser or audit run)
n-a: COST-12, COST-22, COST-27, COST-29, COST-32, COST-33, COST-34, COST-35, COST-36, COST-40 (leader rules)

DONE POLISH-win
