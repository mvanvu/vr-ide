# TS2 — Real-window terminal test harness

Worktree: /home/vu-dev/DEV/vr-ide/.worktrees/ts2 (branch team/ts2). Not committed (leader commits).

## Files
tests/window/run.sh
docs/window-tests.md

## What was done
- tests/window/run.sh: started from the previous draft; renamed env vars to VR_IDE_WINDOW_* and the test URL to a neutral one. Xvfb + xdotool drive the built window; copies are read back with xclip (xclip, xdotool, Xvfb, ImageMagick all present; xsel is absent and not needed).
- Waits are on state (window search --sync, clipboard polling, file/size polling); the remaining sleeps are short input pacing.
- docs/window-tests.md: short plain-language run note.
- Profile wiring (profile lives in the main tree, not touched): add a row to `.ai-dev-team/project-profile.md` commands table:
  `| window test (opt-in, real window) | bash tests/window/run.sh <path-to-vr-ide> (needs Xvfb, xdotool, xclip, ImageMagick; exit 2 = tools missing) | verified (TS2) |`

## Run (debug build at $TEAM_WS/qa-artifacts/TS2/target/debug/vr-ide, built via run-heavy.sh)
```
ok    a3 drag over wide CJK characters copies them exactly
ok    b selection in scrollback is unchanged after more output arrived
ok    c2 Shift+drag over a mouse-reporting program selects and sends it nothing
ok    c1 plain drag over a mouse-reporting program sends it mouse bytes
ok    c3 Shift+drag over a full-screen mouse app selects and copies its text
ok    d ctrl+shift+c copies the selection to CLIPBOARD
ok    e wheel up scrolls the view away and wheel down brings it back
ok    f ctrl+click on a URL hands it to the opener
FAIL  a1 drag across two lines: clipboard ok, PRIMARY still 'SENTINEL'
FAIL  a2 wrapped line: a newline appears inside the wrap ("...w02\n7...")
2 check(s) failed
```
- a1: expected until TS1 (copy-on-select does not reach PRIMARY yet).
- a2: expected until TS1 (a wrapped row is copied with a newline at the wrap).
- Final run after TS1 merges is still needed.
- Red proof: the two failures above are real product gaps the script detects.

## Self-review
Harness only; no terminal code touched. Selection checks read both CLIPBOARD and PRIMARY. Cleanup kills Xvfb and the window on exit; nothing left running.

## Decisions
D1 (TS2): xsel absent, xclip present, so xclip is the only reader.
D2 (TS2): profile row is given here, not edited, because the profile is in the main tree.

## Rule compliance
| Rule | Status | Evidence |
|---|---|---|
| BASE-14 | pass | build and run as background tasks, output read once |
| BASE-24 | pass | no git add/commit/stash; files listed under ## Files |
| BASE-38 | pass | no Rust files changed, nothing to format |
| COST-5 | pass | script trap kills Xvfb and vr-ide; no process left running |
| USER-5 "vr-ide has its own hotkey set, one key per command, no alternative/fallback keys; vr-ide's own window is the reference for keys; no key the desktop itself takes. Never ask the user to pick keys; propose the set, apply it, show the table." | pass | script uses existing keys only (ctrl+` , ctrl+shift+c); no key added |
| USER-13 "vr-ide code makes every decision it can; the model only handles what code cannot." | pass | script decides every check by code |
| USER-21 "README, docs, code comments, tests, snapshots, commit messages and team notes never name the user's other projects, customers, hosts, key files, accounts or company." | pass | no such names |
| USER-22 "remove everything means everything — no compatibility stubs, no retired-name lists, no mention left in code, tests, i18n or docs; grep the whole repo for removed names before DONE and list zero hits." | n-a | nothing removed (env var rename was inside the new file; grep for T2_ in tests/window: 0 hits) |
| USER-25 "user docs (README, docs/) use plain everyday language, short sentences, one line per feature; no internal reasons or decision IDs." | pass | docs/window-tests.md short sentences, no IDs |
| REAL-1 | n-a | no screen built |

n-a: BASE-1..BASE-13, BASE-15..BASE-23, BASE-25..BASE-37, BASE-39..BASE-54 (test script and doc only) · COST-1..COST-4, COST-6..COST-31 · GOLDEN rules (no product code)

## Fix round 1 (qc HIGH + 2 minors)
- Cleanup hang: stop_proc in tests/window/run.sh sends TERM, checks `kill -0` for up to 3 s, then KILL; used for vr-ide and Xvfb.
- Red: the old script (copy in qa-artifacts/TS2/red/) printed its last line then hung 190 s+ with vr-ide and Xvfb alive (red.log); stopped by hand by pid.
- Green: fixed script, same binary: finished in 47 s total, exit=1 (a1, a2 still expected until TS1; 8 ok), no vr-ide/Xvfb of the run left (green.log).
- a1 message prints "clipboard 'as expected'" when only PRIMARY failed. docs/window-tests.md now says exit 0 = all passed, 1 = any failed.
- SIGTERM while idle (no code changed): crates/vr-ide/src/window_frontend.rs:325-345 registers SIGTERM with signal_hook flag::register, so the signal only sets a flag (`sigterm`) that the window loop reads; the default action comes back only after the exit wrote recovery (SigtermDefault, line ~215). While the window is idle no event wakes the loop, so the flag is not read and the process lingers. Likely a product defect (an idle window ignores `kill`, e.g. from a service manager); worth a separate task to wake the loop on the signal. The harness does not depend on it.

## Files
tests/window/run.sh
docs/window-tests.md
DONE TS2
