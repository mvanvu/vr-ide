# QC report: MEDIA (MP-1..MP-5, AC-1..AC-14)

Build under test: `qa-artifacts/MEDIA-gate/vr-ide`, dev build of commit 949c7ce8, sha256 8e515155d31d4377 (same hash printed by every run). The HEAD that `walk.py` prints (949c7ce8, 09f44be2, e4d2448b) is the repository's HEAD at run time, which moved during the walk; the binary did not change.

Engine: the native window on a private Xvfb display, `vr-ide --tui` on a pty, a private sshd on 127.0.0.1. Check set: `qa-artifacts/MEDIA-qc/walk.py`. Screenshots and screen dumps: `qa-artifacts/MEDIA-qc/shots/`. The 40-minute budget was exceeded, mostly by waiting for the heavy-run slots.

## Progress by flow group
- window flows: all driven except the palette-row half of `double-click`.
- --tui flows: all driven.
- SSH flows: not driven (harness).

## Flows
| Flow | AC | Result | Evidence |
|---|---|---|---|
| open-cli | 1,2,3 | pass | open-cli.png: 64x48 not enlarged, ctrl+q quits |
| open-explorer | 1 | pass | Enter and click on the explorer row both draw the picture |
| open-link | 1,14 | pass | open-link-small.png (picture), open-link-plain.png (SVG as text at line 3) |
| formats | 1,2 | pass | fmt-*.png; EXIF jpg drawn 40x80 red on top; 1x1 png has its one red pixel |
| alpha-over | 2 | pass | alpha.png: checker under the transparent part |
| zoom-pan | 3,4 | pass | keys, wheel, drag; zoom-max.png (1600 %), large-fit.png, large-100.png |
| overlay-tabs-resize | 1,2 | pass | over-palette.png, over-menu.png on top of the picture; tab switch and resize restore it |
| gif-idle | 5 | pass | loops; CPU over 5 s: shown 0.06 s, hidden 0.06 s, still picture 0.08 s |
| bad-files | 8 | pass | tui-broken.png.txt, tui-text.png.txt, tui-empty.svg.txt, tui-huge.png.txt; typing works after |
| svg-hostile | 8,14 | pass | svg-href.png: no local file drawn, no connection |
| disk-change | 11 | pass | disk-changed.png; disk-deleted.png: "(deleted)" mark, last picture kept |
| save-guards | 9 | pass | save-0..3.png cover all four tabs (mp4, png, gif, svg); bytes, mtime, inode unchanged; save-quit-question.png lists only note.txt |
| save-tui | 9 | pass | refusal shown, no Save As dialog, nothing in recovery after kill -9 |
| session | 1,14 | pass | a seeded `session.toml` holding only `path` opens; text and picture both restored (session-after.png, session-svg.png) |
| svg-routes | 14 | pass | label click, palette both ways, search result, explorer menu, New File new.svg |
| unsaved-svg (added) | 14 | pass | unsaved-svg.txt: "has unsaved changes; save it first", text and file kept |
| video-cover | 3,6 | pass | video-*.png, portrait is tall, no launch on open, one click gives one launch |
| video-link | 6 | pass | Enter and link: one `file://` argument each; playlist named .mp4 not handed over |
| video-names | 6 | pass | odd and non-UTF-8 names arrive byte for byte |
| opener-fails | 6 | pass | "No player on this computer could open v.mp4" |
| no-ffmpeg | 7 | pass | no-ffmpeg.txt, design-noffmpeg-en.png |
| ffmpeg-killed | 12 | pass | --tui: child gone after close tab, quit, SIGTERM |
| player-kept | 12 | pass | player still alive after quit |
| tui-sizes | 2,3,4 | pass | 80x24, 120x40, 40x12, truecolor and 256 (tui-*.png/.txt) |
| language-vi | 13 | pass | vi.txt, design-*-vi.png |
| design-shots (added) | 7,8,13 | pass | design-*.png |
| probe-keys (added) | - | harness probe | showed xdotool adds Alt to function keys on Xvfb; the harness now sends key codes |
| double-click (added) | 6 | partly driven | explorer double click: no launch (passed). Palette-row double click: not driven |
| ssh | 10,6,11,12 | not driven | see below |
| svg-switch-ssh (added) | 14,10 | not driven | see below |

Harness faults corrected on the way (no product change): explorer hidden at window start; function keys sent with Alt; the runtime and state paths too long for the ssh control socket; a pid file the fake ffmpeg could not fill; surrogates in screen dumps. The first `save-guards` pass switched no tabs and was replaced by the rerun above.

## Acceptance criteria
| AC | Verdict | Note |
|---|---|---|
| AC-1 | pass (local) | explorer, file palette, link, command line, session restore; SSH entry path not tested |
| AC-2 | pass | |
| AC-3 | pass | picture: size, format, file size, zoom; video: 320 x 240, 0:02, 2.2 KB |
| AC-4 | pass | |
| AC-5 | pass | |
| AC-6 | pass | the palette-row double click is not proven on this build |
| AC-7 | pass | the deb `depends` line has no ffmpeg |
| AC-8 | pass | responsiveness during a long load not timed |
| AC-9 | pass | format, undo through menus and replace in project on a media tab not driven beyond the keys and palette |
| AC-10 | not tested | |
| AC-11 | pass (local) | |
| AC-12 | pass | workspace switch while a cover is made not driven |
| AC-13 | pass | en and vi: 808 keys each, none missing; README.md and docs/usage.md describe the feature |
| AC-14 | pass (local) | over SSH not tested |

## Defects
No blocking or major defect found.

### D1 (low): every key pressed on a media tab adds one more warning that stays
Steps: open `small.png`; type `abcdef`.
Expected: one refusal message.
Actual: one warning per key, none expiring: "small.png is only shown here; it cannot be edited or saved (+5 more - Esc)"; after the save-guard keys "(+74 more)". Each needs its own Esc or click, and the warnings of one file follow the user to the other tabs.
Evidence: shots/save-3.png, shots/session-f1-typed.png.

### D2 (low): the message for a deleted picture speaks of a "buffer"
Steps: open `small.png`; delete the file on disk.
Expected: plain words about the picture.
Actual: "small.png was deleted on disk; the buffer is kept" (the text-file message).
Evidence: shots/disk-deleted.png.

## Known on this build (reported by the leader, fixed in newer code)
A server picture changed while the link was down stays old; pictures of closed or hidden tabs still decode. Neither was observed: no flow drove them.

## Not driven
- AC-10 and everything over SSH (`ssh`, `svg-switch-ssh`: server picture, 16 MiB limit, private video copy and its removal, server change, Save As around the switch and after a rename). The last run connected and listed the server files, but Connect leaves the focus in the SSH terminal, so the file name the harness typed for Go to File went to the shell (`ssh-picture.txt`: "small.png: command not found"). Three corrections used and budget spent. Harness problem, no product verdict.
- Double click on the palette row that uncovers a video: the harness looked for "Open as Picture", which the palette does not offer on a video ("No matching commands", dbl-palette.png), so no row was pressed; its final single click only closed the palette. A single click giving exactly one launch is proven by `video-cover`.
- Save all at quit, format and replace in project on a media tab, workspace switch during a cover, outside-link question, hung network folder.
- A real desktop player (never started).

## Screens for the design review (shots/)
picture `alpha.png`; small picture `open-cli.png`; zoomed `zoom-max.png`; SVG with label `fmt-text.png`, `design-svg-vi.png`; video cover with link `video-v.png`, `design-cover-vi.png`; video without ffmpeg `design-noffmpeg-en.png`, `design-noffmpeg-vi.png`; error `design-error-en.png`, `design-error-vi.png`; popups on top `over-palette.png`, `over-menu.png`; deleted mark `disk-deleted.png`; --tui 80x24 `tui-80x24-true.png` + `.txt`.

## Rule check MEDIA
| Rule | Result | Evidence |
|---|---|---|
| AC-1..AC-9, AC-11..AC-14 | pass | table above, local paths |
| AC-10 | n-o | not driven |
| BASE-23 | n-o | local entry paths pass; SSH not driven |
| BASE-26 | n-a | per brief |
| BASE-30 | pass | sandboxes, sshd keys and runtime folders removed |
| BASE-46 | pass | binary hash above |
| BASE-53 | pass | old-shape session file opens (`session`) |
| COST-5 | pass | no walk, Xvfb or sandbox process left at the end. One earlier run left two remote helpers, stopped by run-heavy; the harness now stops them itself |
| COST-19 | pass | one check set, walk.py |
| COST-21 | pass | failures classified as harness, none root-caused |

QC_BLOCKED MEDIA
