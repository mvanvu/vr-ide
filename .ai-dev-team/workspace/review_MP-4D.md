# Review MP-4D (media preview docs), commit 3078d954, checked against e28e257d

Verdict: APPROVED (no blocker or major; 2 minor).

Skills loaded: ai-dev-team:code-review-checklist.

## Files read

| File | Why |
|---|---|
| README.md | diff |
| docs/usage.md | diff and the new section |
| docs/keymap.md | diff and the command table |

## Claims

Paths are under crates/vr-ide/src unless another crate is named.

| Sentence | file:line | Result |
|---|---|---|
| Images open in a tab; a video shows its first frame and opens in your own player | media.rs:583, media.rs:1266 | right |
| Optional: `ffmpeg`, for video cover pictures | crates/vr-media/src/video.rs:55 | right |
| Formats png, jpg, jpeg, gif (animated), webp, bmp, ico, svg | crates/vr-media/src/kind.rs:14 | right |
| Window shows real pixels; `--tui` coarse colour blocks | ui/media_view.rs:58 | right |
| Picture keys `+` / `-`, `0`, `1`, arrows, with focus | media.rs:1522 | right |
| Wheel zooms, drag moves | media.rs:1588 | right |
| Zoom 10 % to 1600 %; Fit never enlarges | media.rs:57, media.rs:461 | right |
| A picture tab never changes its file | media.rs:598, media.rs:716 | right |
| Go to Line does not work over a picture | commands/nav.rs:18 | right |
| Video formats mp4, m4v, mov, webm, mkv, avi | crates/vr-media/src/kind.rs:16 | right |
| Video shows first frame, length and size | media.rs:1462 | right |
| `enter` or click on cover / link opens the computer's player | media.rs:1527, media.rs:1573 | right |
| vr-ide does not play video | media.rs:13 | right |
| Cover needs ffmpeg, optional, not in the package | crates/vr-media/src/video.rs:55 (no ffmpeg in packaging) | right |
| Without it: name, size and link | ui/media_view.rs:161 | right |
| An SVG opens as a picture | crates/vr-media/src/kind.rs:15 | right |
| Open as Text: explorer menu, palette, info line label | commands/explorer_menu.rs:234, commands/palette.rs:86, media.rs:1579 | right |
| Open as Picture in the palette; save first | commands/palette.rs:87, place_jobs.rs:620 | right |
| Search result or terminal link with a line opens the text | commands/search.rs:1295, links.rs:690 | right |
| A new `.svg` file opens as text | commands/explorer.rs:3118 | right for a file made in vr-ide (finding 1) |
| At the next start a local file comes back as left | session.rs:503, session.rs:995 | right |
| Server images and videos up to 16 MiB; SVG picture up to 8 MiB | crates/vr-remote/src/fs.rs:1208, crates/vr-proto/src/limits.rs:37, crates/vr-media/src/svg.rs:24 | right |
| Server video copied to a private file, removed when vr-ide ends | media.rs:943, media.rs:578 | right |
| keymap: two new command rows | commands/file.rs:52, commands/file.rs:59 | right (finding 2) |
| keymap: Picture tab row | media.rs:1543 | right |
| keymap: Video tab row | media.rs:1527 | right |

## Findings

[minor] docs/usage.md (SVG list) - "A new `.svg` file" can be read as any new file
Scenario: an SVG made by another program opens as a picture, not as text.
Fix: "A `.svg` file you create in vr-ide opens as text."

[minor] docs/keymap.md (command table) - Open as Text sits under "(palette only)"
Scenario: the heading says palette only, but the command is also in the explorer menu and on the info line.
Fix: change the heading to "Commands without a default key".

## Rule check T MP-4D

| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff is README.md, docs/usage.md, docs/keymap.md only |
| BASE-2 | pass | claim table above, no false sentence |
| BASE-6 | pass | English, no history wording in the added lines |
| BASE-16 | pass | existing README lists and keymap tables extended; one new usage.md section for the new feature |
| BASE-32 | pass | D-MP-2 (usage.md "optional and not part of the package"), D-MP-3 ("An SVG opens as a picture"), D-MP-12 (commands/nav.rs:18) |
| AC-13 | pass | README.md bullet and usage.md section in plain language |
| USER-21 | pass | added lines name no project, host, account or company |
| USER-25 | pass | short plain sentences, one line per feature, no decision IDs |

APPROVED MP-4D
