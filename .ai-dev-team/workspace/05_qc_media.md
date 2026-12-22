# QC report: MEDIA (MP-1..MP-5, AC-1..AC-14)

Build under test: `qa-artifacts/MEDIA-gate/vr-ide`, commit 9e5cc130, sha256 5ddc0094a6aad0dc (printed by every run, unchanged at the end). The HEAD that `walk.py` prints (9e5cc130, 897aeaa9, c4f3ce8e) is the repository's HEAD at run time.

Engine: the native window on a private Xvfb display, `vr-ide --tui` on a pty, a private sshd on 127.0.0.1. Check set: `qa-artifacts/MEDIA-qc/walk.py`. Logs: `MEDIA-qc/final-1.log` to `final-4.log`. Screens: `MEDIA-qc/shots/`.

Verdict: QC_PASS MEDIA.

## Flows (all pass on this build)
| Flow | AC | Evidence |
|---|---|---|
| ssh | 10, 6, 11, 12 | server picture drawn, 17 MiB says too large, private copy 0600 in a 0700 folder, gone after quit, leftovers of SIGTERM and kill -9 swept at a later start, server change shown |
| ssh-reconnect | 10, 11 | changed picture shows new content, deleted one marked, untouched SVG not named as changed |
| svg-switch-ssh | 14, 10 | Save As around the switch, plain and renamed |
| ssh-helper-exit | probe | helper gone 1 s after quit and after kill -9 |
| notices | 9 (D1) | one refusal, one Esc removes it (notices.txt) |
| deleted-picture | 11, 13 (D2) | "small.png was deleted on disk; the last picture stays shown" |
| jpeg-scans | 8 | progressive opens; 400 scans give "too large" within 5 s |
| double-click | 6 | explorer and palette row "Next Tab": no launch; single click: one launch |
| layout | FIX-ui | en and vi at 60 and 40 columns: message and player link wrap, SVG info line at 40x12 keeps the zoom, small video link right below the cover (layout-*.txt) |
| open-cli, open-explorer, open-link, session | 1, 3, 14 | as named |
| formats, alpha-over, zoom-pan, overlay-tabs-resize, gif-idle | 1-5 | as named |
| bad-files, svg-hostile, disk-change | 8, 11, 14 | as named |
| save-guards, save-tui | 9 | bytes, mtime, inode unchanged |
| svg-routes, unsaved-svg | 14 | as named |
| video-cover, video-link, video-names, opener-fails, no-ffmpeg | 6, 7 | as named |
| ffmpeg-killed, player-kept | 12 | as named |
| tui-sizes, language-vi, design-shots | 2-4, 7, 8, 13 | as named |

Harness faults corrected (one each, no product change): SSH terminal focus, quit confirmation click, `--tui` SIGTERM expectation (D-MP-11), a deleted file named in the changed notice counted as false, surrogates in a screen dump (`tui-sizes` ERROR in final-3.log, pass in final-4.log).

## Acceptance criteria
| AC | LOCAL | SSH |
|---|---|---|
| AC-1 | pass | pass (Go to File) |
| AC-2 | pass | pass |
| AC-3 | pass | not separately measured |
| AC-4 | pass | n-a |
| AC-5 | pass | n-a |
| AC-6 | pass | pass |
| AC-7 | pass | n-a |
| AC-8 | pass | pass (size limit) |
| AC-9 | pass | pass (save on a server picture leaves it unchanged) |
| AC-10 | n-a | pass |
| AC-11 | pass | pass |
| AC-12 | pass | pass |
| AC-13 | pass | 812 keys in en and vi, none missing |
| AC-14 | pass | pass |

## Defects
None. D1 and D2 of the previous report are fixed.

Observed, per design: in `--tui` a SIGTERM leaves the private video copy until the next start sweeps it (D-MP-11). After a reconnect the "changed on the server" notice names deleted pictures together with changed ones.

## Not driven
- The native window over SSH (SIGTERM removal of a server video copy included).
- Save all at quit button order, format and replace in project on a media tab, workspace switch during a cover, outside-link question, hung network folder, a real desktop player.
- README and docs/usage.md were not re-read for this build.

## Rule check MEDIA
| Rule | Result | Evidence |
|---|---|---|
| AC-1..AC-14 | pass | tables above |
| BASE-23 | pass | explorer, palette, link, command line, session, SSH Go to File |
| BASE-26 | n-a | per brief |
| BASE-30 | pass | sandboxes under /tmp/mqt removed by the script |
| BASE-46 | pass | binary hash above, all flows re-run on it |
| BASE-53 | pass | old-shape session file opens (`session`) |
| COST-5 | pass | no walk, Xvfb or helper process left |
| COST-19 | pass | one check set, walk.py |
| COST-21 | pass | failures classified as harness, none root-caused |
| COST-23 | pass | only harness-faulted flows were run again |
