# MP-4D README and docs of the media preview
- Files changed: README.md, docs/usage.md, docs/keymap.md
- Tests added: none (docs only)
- Commands run: none (no cargo). No test checks these three files against code; only docs/commands.md is checked (slash_tests.rs:1006), and it was not changed.
- Deviations: added the 8 MiB SVG limit (crates/vr-media/src/svg.rs:24, media.rs:1018), so the SSH 16 MiB line is not read as covering SVG.
- Out-of-scope issues noticed: the SVG switch (MP-4C) is still being coded; "Open as Text" / "Open as Picture" lines come from its notes and AC-14 and must be checked once it builds.

## Progress
- 13:11 read spec, MP-4C notes, docs, media.rs keys.
- 13:11 edited README.md, docs/usage.md, docs/keymap.md; diff reviewed.

## Claims and proof
- Image formats, opens in a tab: spec Formats, AC-1
- Real pixels; --tui colour blocks: AC-2
- Keys + - 0 1 arrows, only with focus: AC-4, media.rs:1517-1548
- Wheel zooms, drag moves: AC-4, media.rs:1554-1590
- Zoom 10-1600 %, fit never enlarges: D-MP-5 (spec)
- GIF animated: AC-5
- Picture tab never changes its file: AC-9
- Go to Line not over a picture: brief D-MP-12; MP-4C notes Decisions
- Video formats, first frame, length and size: spec Formats, AC-3, AC-6
- Enter / click opens computer's player; no playing inside: AC-6, media.rs:1521-1530
- ffmpeg optional, not in package; fallback tab: AC-7
- SVG picture, Open as Text (menu, palette, label): AC-14
- Open as Picture after saving: MP-4C notes (open_as_picture), place_jobs.rs:610-621
- Search result / terminal link with line opens text: AC-14; MP-4C notes items 9-10
- New .svg opens as text: MP-4C notes item 11
- Local file comes back the same way: AC-14; MP-4C notes item 12
- No default key for both commands: brief; MP-4C notes item 3
- SSH 16 MiB; private copy removed at exit: AC-10
- SVG 8 MiB: crates/vr-media/src/svg.rs:24

## Self-review
Diff read once. Only docs changed; no decision IDs, history or private names; existing sections extended except one new usage.md section (no existing one covers pictures).

## Rule compliance
| Rule | Result | Evidence |
|---|---|---|
| BASE-1 | pass | diff: README.md, docs/usage.md, docs/keymap.md |
| BASE-2 | pass | Claims and proof list |
| BASE-4 | pass | diff reviewed; no test or build applies to docs |
| BASE-6 | pass | English, no history |
| BASE-16 | pass | feature list, requirements, keymap tables extended |
| BASE-32 | pass | D-MP-2, D-MP-3, D-MP-12 followed |
| AC-13 | pass | README.md feature line, docs/usage.md "Pictures and video" |
n-a: BASE-3 (docs only, no behaviour to test)
n-a: BASE-9 (no secrets or private names added)

DONE MP-4D
