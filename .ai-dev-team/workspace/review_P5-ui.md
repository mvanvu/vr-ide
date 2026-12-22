# Review P5-ui: design QA of the picture and video tabs

Build: the QC binary of commit 949c7ce8 (sha256 8e515155d31d4377). `media_view.rs` is unchanged since then; `media.rs` and the texts are being edited, so line numbers refer to `media_view.rs`.
Two sources: QC's shots, and own captures of the same binary with QC's harness for states no shot had (`qa-artifacts/P5-ui/cap.py`, `cap2.py`, output in `P5-ui/shots/`).
The app has one dark theme; "true" and "256" are the terminal colour depths.

## Images
QC shots are in `qa-artifacts/MEDIA-qc/shots/`. "Sheet" = seen scaled to half size in one contact sheet, not at full size.

| Image | Size | Theme | Result |
|---|---|---|---|
| alpha.png, open-cli.png, zoom-max.png | 1200x760 window | dark | ok: centred, info line complete |
| large-fit.png, large-100.png | 1200x760 | dark | ok |
| fmt-text.png, design-svg-vi.png | 1200x760 | dark | ok: label underlined, bold, blue; vi not clipped |
| video-v.png, design-cover-vi.png, video-portrait.png | 1200x760 | dark | finding 3 |
| design-noffmpeg-en.png, design-noffmpeg-vi.png | 1200x760 | dark | ok: name and link together, no error |
| design-error-en.png, design-error-vi.png | 1200x760 | dark | ok: plain sentence, centred |
| disk-deleted.png | 1200x760 | dark | mark ok on tab and status line; message is D2 (known) |
| over-palette.png, over-goto.png, over-menu.png | 1200x760 | dark | ok: popups fully on top, pane edge drawn over the picture |
| over-text-tab.png, over-resized.png | 1200x760, 700x500 | dark | ok: no leftovers |
| save-3.png, save-quit-question.png, session-svg.png | 1200x760 | dark | ok; repeated notice is D1 (known) |
| fmt-one, fmt-pic, fmt-plain, fmt-rotated, "fmt-sp ace #%20 'q'", disk-changed, svg-href, dbl-palette, dbl-explorer, session-after, session-f1, open-link-small (.png) | 1200x760 | dark | sheet only: no layout fault seen |
| tui-80x24-true.png + .txt | 80x24 | dark, true | ok |
| tui-40x12-true.png + .txt | 40x12 | dark, true | ok for a JPEG |
| no-ffmpeg, opener-fails, video-tui, video-playlist, tui-broken, tui-empty, tui-huge, unsaved-svg, save-tui-saveas, svg-menu, svg-picture, svg-search, svg-new, vi (.txt) | 120x40 | dark, true | ok: messages plain and whole |
| P5-ui: cover, noffmpeg, svg, broken, large (en, vi) | 80x24 | dark, true | ok |
| P5-ui: cover, noffmpeg (en) | 40x12 | dark, true | finding 1; vi link fits |
| P5-ui: svg (en, vi) | 40x12 | dark, true | finding 2 |
| P5-ui: lock (en, vi) | 80x24, 40x12 | dark, true | finding 1 |
| P5-ui: link-explorer (en, vi) | 80x24, 40x12 | dark, true | ok at 80x24; at 40x12 the PNG info line is cut in a 24-column editor, accepted |

Not opened: the 256-colour and 120x40 `tui-*` shots, `save-0..2.png`, `keys-*.png`, `open-link-plain.png`, `dbl-after-palette.png`, `session-before.png`, `session-as-text.png`, `session-f1-typed.png`, `fmt-alpha.png`, `fmt-large.png`. The `ssh-*.txt` dumps show no media tab.
Files of `P5-ui/shots` named `*-tree` show no explorer (it closes when a file opens) and `outside-*` / `restored-*` do not show the "outside the workspace" message; they prove nothing about those states.

Contrast measured from pixels: info line and messages 6.3:1, link and label 5.7:1, deleted mark 5.0:1, notice 7.7:1, status line 11.9:1.

## Findings
Details and fixes: `qa-artifacts/P5-ui/findings.json`.
1. [major] `crates/vr-ide/src/ui/media_view.rs:171` — messages and the English player link are cut to one line.
   - Seen: `lock-en-80x24.txt`, `lock-*-40x12.txt`, `cover-en-40x12.txt`, `noffmpeg-en-40x12.txt`.
   - Derived from text length and code, not captured: "Not connected to the server…" (67) and "This link leads out…" (76) in the 60-column editor beside the explorer at 80x24.
2. [major] `crates/vr-ide/src/ui/media_view.rs:93` — an SVG's info line loses the zoom at 40x12, in Vietnamese the file size too. Major by the clipping anchor; it affects only narrow editors.
3. [minor] `crates/vr-ide/src/ui/media_view.rs:158` — the link of a small video stands 9 to 11 empty rows below its cover.

## Files read
| File | State |
|---|---|
| crates/vr-ide/src/ui/media_view.rs | read |
| crates/vr-ide/src/media.rs | read in part: info, message, failure texts, placement, zoom keys |
| crates/vr-ide/src/i18n/en.toml, vi.toml | read in part: `[media]` and the deleted / open-as texts |
| crates/vr-ide/src/theme/palette.rs, ui/layout.rs | read in part: colour floors, explorer width |
| docs/usage.md | read in part: video and SVG section |

## Rule check P5-ui
| Rule | Result | Evidence |
|---|---|---|
| REAL-3 (density) | pass | one info row, no decoration |
| REAL-4 (palette, contrast) | pass | ratios above |
| REAL-6 (short copy) | pass | `[media]` texts, en and vi |
| REAL-9 (with and without cover) | pass | video-v.png, design-noffmpeg-en.png |
| REAL-11 (no wasted space) | fail (minor) | finding 3 |
| REAL-12 (design source) | n-a | USER-3: no design file |
| REAL-1, 2, 5, 7, 8, 10, 13 | n-a | web, seed-data or design-file rules, or nothing of the kind in these tabs |
| EASE-1, EASE-3 | pass | one action per tab; Enter, link or cover |
| EASE-2 (steps counted) | n-a | no UI spec |
| EASE-4 (errors say how to recover) | fail | finding 1 |
| EASE-5 (walked as a new user) | n-o | screenshots only |
| USER-25 | pass | texts are plain in both languages; D2 excluded |
| AC-2 | pass | over-*.png, tui-*.png |
| AC-3 | fail | finding 2; complete at 80x24 and in the window |
| AC-6 | pass | look of cover and link, opener-fails.txt; finding 3 is polish |
| AC-7 | pass | design-noffmpeg-*.png |
| AC-8 | fail | finding 1: long messages cut; broken, empty and too-large states ok |
| AC-13 | pass | all screens opened in vi show Vietnamese texts |
| Loading and "Opening…" states | n-o | no shot; code draws one dim centred line |

CHANGES_REQUESTED
