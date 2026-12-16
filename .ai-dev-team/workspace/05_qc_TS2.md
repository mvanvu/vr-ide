# QC TS2 (Verify mode)
Binary: $TEAM_WS/qa-artifacts/TS2/target/debug/vr-ide (reused). Evidence: $TEAM_WS/qa-artifacts/TS2-qc/{run1,run2,int}.out
Tools present: Xvfb, xdotool, xclip, ImageMagick, xdpyinfo (no browser needed).

## Checks
| what | evidence | result |
|---|---|---|
| Run 1 and Run 2 case results | identical: a1 FAIL, a2 FAIL, a3,b,c1,c2,c3,d,e,f ok | pass (same both runs; a1/a2 expected to fail until TS1) |
| Exit code 1 on failed case | exit=1 both runs (after cleanup was unblocked) | pass |
| Exit 2 on missing tool | PATH without xdotool in subshell: "missing: xdotool" + install line, exit=2 | pass |
| Exit 0 | not reachable on this base (a1/a2 fail) | not run |
| Private display / user clipboard | uses Xvfb :91 (first free from :90), DISPLAY exported only inside script; user's :0 clipboard afterwards still held their own text, no SENTINEL | pass |
| INT mid-run | timeout -s INT to the script: cleanup ran, no Xvfb/vr-ide of this run left (ps) | pass |
| Cleanup at normal end of run | script prints final line, then hangs forever in cleanup: vr-ide (SigCgt has SIGTERM) does not exit on SIGTERM while idle, `wait $IDE_PID` blocks, Xvfb stays up. Both runs hung >3 min until I killed my own Xvfb. | FAIL |
| Waits poll state | wait_clip/wait_file/wait_size poll every 0.1s with bounds; fixed sleeps are 0.3-1.5s settle pauses | pass |
| Docs | docs/window-tests.md plain, short sentences, no decision IDs; mentions exit 1 and 2 (not 0) | pass (minor: exit 0 not stated) |

## Findings
- HIGH tests/window/run.sh:63-66 (cleanup): `kill "$IDE_PID"; wait "$IDE_PID"` blocks forever when vr-ide ignores SIGTERM while idle (reproduced twice, state Sl on ep_poll). The run never returns, leaks Xvfb + vr-ide (BASE-15 spirit: nothing may stay running), and the exit status is never delivered to a CI caller. Fix: kill Xvfb as well before waiting, or `kill -TERM`, bounded poll (kill -0, ~3 s), then `kill -KILL`; same for Xvfb.
- LOW run.sh a1 failure message: `msg_c` unset when the clipboard half passed, so it prints "clipboard 'ok'" even though PRIMARY is the failing one (cosmetic, but misleading).
- LOW docs/window-tests.md does not say exit 0 means all passed.
- Note: a stale Xvfb :90 (another agent's TS1 run, pid 2299082) is still running; not from TS2.

## Rule check
| rule | result | evidence |
|---|---|---|
| BASE-15 (cleanup leaves no Xvfb/vr-ide) | fail | normal-end cleanup hangs and leaves both running; INT path clean |
| BASE-14 | pass | long runs as background tasks, no polling loops, no pkill; only my own PIDs killed |
| USER-21 | pass | grep of both files: only example.test URL, no hosts/customers/projects |
| USER-25 | pass | plain short sentences, no IDs in the doc |

QC_FAIL TS2

## Re-check (82f6dae5)
- Full run on the same binary: same results (a1, a2 FAIL as expected; a3, b, c1, c2, c3, d, e, f ok). The script returned exit=1 on its own, no hang; the run ended 65 s before my next check and no Xvfb or vr-ide of the run was left (ps empty).
- INT mid-run: cleanup done, ps empty after, no Xvfb/vr-ide of the run left.
- Minor 1: a1 message now says "clipboard 'as expected'" - fixed. Minor 2: doc states exit 0 / 1 - fixed.
- Code: stop_proc does TERM, bounded 3 s poll, then KILL, for vr-ide then Xvfb. Correct.

QC_PASS TS2
